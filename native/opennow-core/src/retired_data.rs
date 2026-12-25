use std::fs;
use std::io;
use std::path::Path;

/// Deletes what earlier versions queued for the retired reports service. The files
/// can hold account details and are never sent, so every start removes leftovers,
/// including any written by an older version after a downgrade.
pub fn remove(data_dir: &Path) -> io::Result<()> {
    let reports = data_dir.join("reports");
    let events = data_dir.join("analytics");
    let results = [
        absent_ok(fs::remove_dir_all(reports.join("pending"))),
        absent_ok(fs::remove_file(events.join("spool.jsonl"))),
        absent_ok(fs::remove_file(events.join("spool.jsonl.tmp"))),
    ];
    let _ = fs::remove_dir(reports);
    let _ = fs::remove_dir(events);
    results.into_iter().collect()
}

fn absent_ok(result: io::Result<()>) -> io::Result<()> {
    result.or_else(|error| match error.kind() {
        io::ErrorKind::NotFound => Ok(()),
        _ => Err(error),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "{\"account\":{\"reporter\":\"player@example.com\"}}").unwrap();
    }

    #[test]
    fn queued_reports_and_events_are_deleted_on_every_start() {
        let directory = tempfile::tempdir().unwrap();
        let queued = [
            "reports/pending/0000000000001-0a0b0c0d.json",
            "reports/pending/0000000000001-0a0b0c0d.log.gz",
            "reports/pending/0000000000002-0a0b0c0d.json.tmp",
            "analytics/spool.jsonl",
            "analytics/spool.jsonl.tmp",
        ]
        .map(|name| directory.path().join(name));
        remove(directory.path()).unwrap();
        for _ in 0..2 {
            queued.iter().for_each(|path| write(path));
            remove(directory.path()).unwrap();
            assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
            remove(directory.path()).unwrap();
        }
    }

    #[test]
    fn unrelated_files_survive_the_cleanup() {
        let directory = tempfile::tempdir().unwrap();
        let kept = [
            "settings.json",
            "diagnostics/current.log",
            "reports/mine.txt",
            "analytics/mine.txt",
        ]
        .map(|name| directory.path().join(name));
        kept.iter().for_each(|path| write(path));
        write(
            &directory
                .path()
                .join("reports/pending/0000000000001-0a0b0c0d.json"),
        );
        remove(directory.path()).unwrap();
        assert!(kept.iter().all(|path| path.is_file()));
        assert!(!directory.path().join("reports/pending").exists());
    }
}
