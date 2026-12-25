#[path = "../../../../../../../opennow-core/src/update_apply/archive.rs"]
mod archive;
#[path = "../../../../../../../opennow-core/src/update_apply/verification.rs"]
pub mod verification;

pub fn extract_zip(
    package: &std::path::Path,
    destination: &std::path::Path,
    links: bool,
) -> Result<(), String> {
    archive::extract_zip(package, destination, links)
}
