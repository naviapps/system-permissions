use std::{
    env,
    error::Error,
    fs,
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

use windows::{
    ApplicationModel::PackageId,
    Foundation::Uri,
    Management::Deployment::{DeploymentOptions, PackageManager},
    System::ProcessorArchitecture,
    Win32::{
        System::{
            Com::CoCreateGuid,
            WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
        },
        UI::Shell::UrlCreateFromPathW,
    },
    core::{HSTRING, PCWSTR, PWSTR},
};

use super::msix_layout;

type Result<T = ()> = std::result::Result<T, Box<dyn Error>>;

const TIMEOUT: Duration = Duration::from_secs(180);

struct Apartment;

impl Drop for Apartment {
    fn drop(&mut self) {
        // SAFETY: The fixture initialized this thread's WinRT apartment.
        unsafe { RoUninitialize() };
    }
}

fn require_hosted_runner() -> Result {
    if env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
        || env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted")
    {
        return Err("The MSIX fixture requires a disposable GitHub-hosted Windows runner.".into());
    }
    Ok(())
}

pub(super) fn check() -> Result {
    require_hosted_runner()?;
    super::check_desktop(None);

    let executable = env::current_exe()?;
    let work = env::current_dir()?.join("msix");
    fs::create_dir(&work)?;
    let check = run_worker(&executable, &work);
    let cleanup = fs::remove_dir_all(&work).map_err(|error| {
        format!("Could not remove the MSIX fixture working directory: {error}").into()
    });
    finish([check, cleanup])?;
    println!(
        "MSIX fixture passed and its package, signing materials, and working directory were removed."
    );
    Ok(())
}

fn run_worker(executable: &Path, work: &Path) -> Result {
    let mut child = Command::new(executable)
        .arg("--verify-msix")
        .current_dir(work)
        .spawn()?;
    let deadline = Instant::now() + TIMEOUT;
    let failure = loop {
        match child.try_wait() {
            Ok(Some(status)) => return require_success(status, "MSIX fixture"),
            Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(25)),
            Ok(None) => {
                break format!(
                    "MSIX fixture timed out after {} seconds.",
                    TIMEOUT.as_secs()
                );
            }
            Err(error) => break format!("Could not observe the MSIX fixture: {error}"),
        }
    };
    let _ = child.kill();
    finish([
        Err(failure.into()),
        child.wait().map(|_| ()).map_err(Into::into),
    ])
}

pub(super) fn verify() -> Result {
    require_hosted_runner()?;

    let work = env::current_dir()?;
    let layout = work.join("layout");
    let msix = work.join("permissions.msix");
    let certificate = work.join("fixture.cer");
    let sdk = environment_path("WINDOWSSDKDIR")?
        .join("bin")
        .join(environment_path("WINDOWSSDKVERSION")?)
        .join(environment_path("VSCMD_ARG_HOST_ARCH")?);
    let windows_apps = environment_path("LOCALAPPDATA")?.join(r"Microsoft\WindowsApps");
    let powershell =
        environment_path("SYSTEMROOT")?.join(r"System32\WindowsPowerShell\v1.0\powershell.exe");
    // SAFETY: The Win32 binding supplies the writable GUID output.
    let guid = unsafe { CoCreateGuid()? };
    let suffix = format!("{:08x}{:04x}", guid.data1, guid.data2);
    let package = msix_layout::stage(&layout, &suffix, &env::current_exe()?)?;
    let identity = HSTRING::from(&package.identity);
    let publisher = HSTRING::from(&package.publisher);
    let certificate_command = |script: &'static str| {
        let mut command = Command::new(&powershell);
        command
            .env("MSIX_PUBLISHER", &package.publisher)
            .env("MSIX_CERTIFICATE", &certificate)
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(
                [
                    "$ErrorActionPreference = 'Stop'; $ProgressPreference = 'SilentlyContinue'; ",
                    script,
                ]
                .concat(),
            );
        command
    };

    run(
        Command::new(sdk.join("makeappx.exe"))
            .args(["pack", "/d"])
            .arg(layout)
            .arg("/p")
            .arg(&msix),
        "MSIX creation",
    )?;

    // SAFETY: This is the fixture's main thread. The guard balances successful initialization.
    unsafe { RoInitialize(RO_INIT_MULTITHREADED)? };
    let _apartment = Apartment;
    let manager = PackageManager::new()?;
    let uri = file_uri(&msix)?;
    let registered = || find_packages(&manager, &identity, &publisher);

    let created = certificate_command(concat!(
        "$cert = New-SelfSignedCertificate -Type CodeSigningCert -Subject $env:MSIX_PUBLISHER ",
        r"-CertStoreLocation Cert:\CurrentUser\My -NotAfter (Get-Date).AddDays(1); ",
        "[Console]::WriteLine($cert.Thumbprint)",
    ))
    .stderr(Stdio::inherit())
    .output()?;
    let stdout = String::from_utf8_lossy(&created.stdout);
    let thumbprint = stdout.trim();
    let valid_thumbprint =
        thumbprint.len() == 40 && thumbprint.bytes().all(|byte| byte.is_ascii_hexdigit());
    let creation = require_success(created.status, "MSIX certificate creation");
    if !valid_thumbprint {
        // The fixture has only attempted to create its personal certificate so far.
        let recovery = run(
            &mut certificate_command(
                r"Get-ChildItem Cert:\CurrentUser\My | Where-Object Subject -CEQ $env:MSIX_PUBLISHER |
                    ForEach-Object { Remove-Item -LiteralPath $_.PSPath -DeleteKey }",
            ),
            "MSIX certificate and key recovery",
        );
        return finish([
            creation.and(Err("Expected one MSIX certificate thumbprint".into())),
            recovery,
        ]);
    }
    let personal = format!(r"Cert:\CurrentUser\My\{thumbprint}");
    let trusted = format!(r"Cert:\LocalMachine\TrustedPeople\{thumbprint}");

    let check = (|| -> Result {
        creation?;
        run(
            certificate_command(concat!(
                r"$cert = Get-Item -LiteralPath $env:MSIX_PERSONAL_CERTIFICATE;
                Export-Certificate -Cert $cert -FilePath $env:MSIX_CERTIFICATE | Out-Null;
                Import-Certificate -FilePath $env:MSIX_CERTIFICATE ",
                r"-CertStoreLocation Cert:\LocalMachine\TrustedPeople | Out-Null",
            ))
            .env("MSIX_PERSONAL_CERTIFICATE", &personal),
            "MSIX certificate trust",
        )?;
        run(
            Command::new(sdk.join("signtool.exe"))
                .args(["sign", "/fd", "SHA256", "/sha1", thumbprint])
                .arg(&msix),
            "MSIX signing",
        )?;
        manager
            .AddPackageAsync(&uri, None, DeploymentOptions::None)?
            .join()?
            .ExtendedErrorCode()?
            .ok()?;
        let installed = registered()?;
        if let [id] = installed.as_slice()
            && id.Architecture()? == ProcessorArchitecture::X64
        {
            run(
                Command::new(windows_apps.join(&package.alias)).arg(id.FullName()?.to_os_string()),
                "MSIX desktop acceptance",
            )
        } else {
            Err("The expected x64 MSIX registration was not found.".into())
        }
    })();
    let uninstall = (|| -> Result {
        for id in registered()? {
            manager
                .RemovePackageAsync(&id.FullName()?)?
                .join()?
                .ExtendedErrorCode()?
                .ok()?;
        }
        if !registered()?.is_empty() {
            return Err("MSIX fixture remains installed.".into());
        }
        Ok(())
    })();
    let remove_trusted = run(
        certificate_command(
            r"if (Test-Path -LiteralPath $env:MSIX_TRUSTED_CERTIFICATE) {
                Remove-Item -LiteralPath $env:MSIX_TRUSTED_CERTIFICATE
            }",
        )
        .env("MSIX_TRUSTED_CERTIFICATE", &trusted),
        "MSIX trusted certificate removal",
    );
    let remove_personal = run(
        certificate_command(r"Remove-Item -LiteralPath $env:MSIX_PERSONAL_CERTIFICATE -DeleteKey")
            .env("MSIX_PERSONAL_CERTIFICATE", &personal),
        "MSIX certificate and key removal",
    );
    finish([check, uninstall, remove_trusted, remove_personal])
}

fn finish(results: impl IntoIterator<Item = Result>) -> Result {
    let errors: Vec<_> = results
        .into_iter()
        .filter_map(|result| result.err().map(|error| error.to_string()))
        .collect();
    if !errors.is_empty() {
        return Err(errors.join("\n").into());
    }
    Ok(())
}

fn environment_path(name: &str) -> Result<PathBuf> {
    env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| format!("Expected {name} in the Windows worker environment").into())
}

fn run(command: &mut Command, operation: &str) -> Result {
    let status = command
        .status()
        .map_err(|error| format!("{operation} could not start: {error}"))?;
    require_success(status, operation)
}

fn require_success(status: ExitStatus, operation: &str) -> Result {
    if status.success() {
        Ok(())
    } else {
        Err(format!("{operation} failed ({status}).").into())
    }
}

fn file_uri(path: &Path) -> Result<Uri> {
    let path = HSTRING::from(path.as_os_str());
    let mut url = [0; 2084];
    let mut length = url.len() as u32;
    // SAFETY: The input is NUL-terminated and the output buffer has the stated capacity.
    unsafe {
        UrlCreateFromPathW(
            PCWSTR(path.as_ptr()),
            PWSTR(url.as_mut_ptr()),
            &mut length,
            0,
        )?;
    }
    let length = url.iter().position(|&unit| unit == 0).unwrap_or(url.len());
    Ok(Uri::CreateUri(&HSTRING::from_wide(&url[..length]))?)
}

fn find_packages(
    manager: &PackageManager,
    identity: &HSTRING,
    publisher: &HSTRING,
) -> Result<Vec<PackageId>> {
    let registered = manager
        .FindPackagesByUserSecurityIdNamePublisher(&HSTRING::new(), identity, publisher)?
        .First()?;
    let mut packages = Vec::new();
    while registered.HasCurrent()? {
        packages.push(registered.Current()?.Id()?);
        registered.MoveNext()?;
    }
    Ok(packages)
}
