//! Print the V1 JSON Schema. The development feature stays off in services.

fn main() -> serde_json::Result<()> {
    let schema = dn7_protocol::v1::schema::document();
    println!("{}", serde_json::to_string_pretty(&schema)?);
    Ok(())
}
