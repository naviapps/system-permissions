use objc2::rc::autoreleasepool;
use objc2_foundation::{NSBundle, NSCharacterSet, NSString};
use permissions_core::{Descriptor, Error, Options, Platform, metadata};
use std::collections::HashSet;

/// Reports required usage-description keys missing from the running host's raw Info.plist.
pub fn missing_main_bundle_usage_descriptions(
    permission: &Descriptor,
    options: Option<&Options>,
) -> Result<Vec<String>, Error> {
    autoreleasepool(|_| missing_usage_descriptions(permission, options, &NSBundle::mainBundle()))
}

/// Reports required usage-description keys missing from the bundle's raw Info.plist.
/// Absent, non-string, empty and whitespace-only values are missing. Keys retain metadata order.
pub fn missing_usage_descriptions(
    permission: &Descriptor,
    options: Option<&Options>,
    bundle: &NSBundle,
) -> Result<Vec<String>, Error> {
    let mut keys = metadata(permission, Platform::Macos, options)?.usage_description_keys;
    if !keys.is_empty() {
        autoreleasepool(|_| {
            if let Some(info) = bundle.infoDictionary() {
                let whitespace = NSCharacterSet::whitespaceAndNewlineCharacterSet();
                let (info_keys, info_values) = info.to_vecs();
                // Foundation dictionary lookup compares literal strings. Normalize keys to
                // preserve the canonical equivalence of a Swift bundle lookup.
                let present: HashSet<_> = info_keys
                    .into_iter()
                    .zip(info_values)
                    .filter_map(|(key, value)| {
                        let value = value.downcast::<NSString>().ok()?;
                        (value.stringByTrimmingCharactersInSet(&whitespace).length() > 0)
                            .then(|| key.precomposedStringWithCanonicalMapping())
                    })
                    .collect();
                keys.retain(|key| {
                    !present
                        .contains(&NSString::from_str(key).precomposedStringWithCanonicalMapping())
                });
            }
        });
    }
    Ok(keys)
}
