//! Runs one update service after another for updater.py: a JSON request per line in, a JSON answer per line out.
use opennow_core::updater::UpdaterService;
use serde_json::{Value, json};
use std::cell::RefCell;
use std::io::{BufRead, Write};

fn answer(service: &UpdaterService, request: &Value) -> Value {
    let events = RefCell::new(Vec::new());
    let result = match request["op"].as_str().unwrap() {
        "state" => Ok(service.state()),
        "highlights" => Ok(service.highlights()),
        "pending" => Ok(json!(service.installation_pending())),
        "failed" => {
            service.request_failed(request["message"].as_str().unwrap());
            Ok(Value::Null)
        }
        "check" => service.check(&request["params"]),
        "download" => service.download(&|state| events.borrow_mut().push(state)),
        "install" => service.install(&request["params"]),
        other => panic!("{other}"),
    };
    match result {
        Ok(value) => json!({"ok": value, "events": events.into_inner()}),
        Err(error) => json!({"error": error, "events": events.into_inner()}),
    }
}

fn main() {
    let mut service = None;
    for line in std::io::stdin().lock().lines() {
        let request: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let reply = if request["op"] == "new" {
            service = Some(UpdaterService::new(request["directory"].as_str().unwrap().as_ref()).unwrap());
            json!({"ok": null, "events": []})
        } else {
            answer(service.as_ref().unwrap(), &request)
        };
        println!("{reply}");
        std::io::stdout().flush().unwrap();
    }
}
