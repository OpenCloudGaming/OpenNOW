use opennow_core::update_apply::{PrepareRequest, detect_install_kind, launch_prepared_update, prepare_update};

fn prepare(arguments: &[String]) -> Result<String, String> {
    let prepared = prepare_update(PrepareRequest {
        package: arguments[0].clone().into(),
        expected_version: arguments[1].clone(),
        application_executable: arguments[2].clone().into(),
        application_pid: arguments[3].parse().unwrap(),
        core_pid: std::process::id(),
        kind: detect_install_kind(arguments[2].as_ref(), arguments[0].as_ref())?,
        data_dir: arguments[4].clone().into(),
    })?;
    launch_prepared_update(&prepared)?;
    Ok(format!("started: {}", prepared.outcome_path.display()))
}

fn main() {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    println!("{}", prepare(&arguments).unwrap_or_else(|error| format!("refused: {error}")));
}
