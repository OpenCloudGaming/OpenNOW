include!("../../../../../../../opennow-core/src/update_apply/mod.rs");

pub fn extract_zip(package: &Path, destination: &Path, links: bool) -> Result<(), String> {
    archive::extract_zip(package, destination, links)
}

/// Blood writes a transaction file with sorted keys, Rust in the order of the struct. Both read either.
fn sorted(value: &impl Serialize) -> String {
    serde_json::to_value(value).unwrap().to_string()
}

fn shown<T: serde::de::DeserializeOwned + Serialize>(path: &Path, maximum: u64) -> Result<String, String> {
    let value: T = read_json(path, maximum)?;
    Ok(sorted(&value))
}

/// What the helper makes of one transaction file.
pub fn metadata(kind: &str, path: &Path) -> Result<String, String> {
    match kind {
        "plan" => shown::<Plan>(path, 64 * 1024),
        "outcome" => read_outcome(path).map(|found| sorted(&found)),
        "ack" => shown::<Acknowledgement>(path, 64 * 1024),
        other => panic!("unknown transaction file {other}"),
    }
}

/// Holds the transaction in `directory` as a helper does, until standard input ends.
pub fn hold(directory: &Path) {
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(directory.join("apply.lock")).unwrap();
    let _lock = TransactionLock::acquire(file).unwrap();
    println!("held");
    std::io::stdin().read_to_end(&mut Vec::new()).unwrap();
}

pub fn is_held(directory: &Path) -> Result<bool, String> {
    helper_is_running(&PreparedUpdate {
        plan_path: directory.join("plan.json"),
        outcome_path: directory.join("outcome.json"),
        version: String::new(),
    })
}
