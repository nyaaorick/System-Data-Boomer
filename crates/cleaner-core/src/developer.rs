//! Locations relative to a tool's catalog root. Keep mixed-use tool homes,
//! wrappers, SDKs, checkouts and environments outside actionable selections.
use std::path::Path;

pub(crate) fn artifact_reason(target: &str, relative: &Path) -> Option<&'static str> {
    let name = relative.file_name()?.to_str()?;
    let parent = relative.parent()?;
    match (target, parent.to_str()?, name) {
        ("npm-cache", "", "content-v2" | "index-v5") => Some("npm can fetch these packages again."),
        ("gradle-cache", "caches", "build-cache-1") => Some("Gradle rebuilds these task outputs."),
        ("gradle-cache", "caches/modules-2", "files-2.1") => {
            Some("Gradle can download these dependencies again.")
        }
        ("xcode-derived", "", "ModuleCache.noindex") => Some("Xcode recompiles cached modules."),
        ("xcode-derived", project, "Build" | "Index.noindex")
            if parent.components().count() == 1
                && project.rsplit_once('-').is_some_and(|(name, hash)| {
                    !name.is_empty()
                        && hash.len() == 28
                        && hash.bytes().all(|b| b.is_ascii_lowercase())
                }) =>
        {
            Some("Xcode regenerates project builds and indexes.")
        }
        ("generic-cache", "pip", "http-v2") => Some("pip can fetch these downloads again."),
        _ => None,
    }
}
