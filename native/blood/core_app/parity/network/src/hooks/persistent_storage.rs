pub fn parity(input: &Value) -> String {
    json!(locations_from_products(&input[0], input[1].as_str())).to_string()
}
