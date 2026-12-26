//! Extra resource boundaries, independent of the frozen Transfer V1 corpus.
use dn7_protocol::transfer::v1::{Listing, MAX_BYTES, MAX_LIST_BYTES, decode};
use std::{env, fs, path::PathBuf};

#[test]
fn entry_bytes_do_not_include_external_whitespace_or_separators()
-> Result<(), Box<dyn std::error::Error>> {
    let item = r#"{"name":"目录{中}\"","kind":"directory"}"#;
    let prefix = r#"{"transfer_id":"3b2c96cd-5d27-41bb-b47e-f91c146a0d09","entries":[{"name":"x","kind":"link"},"#;
    let raw = |bytes: usize| {
        format!(
            "{prefix} {}{}}} ]}}",
            &item[..item.len() - 1],
            " ".repeat(bytes - item.len())
        )
    };
    let mut exact = raw(MAX_BYTES);
    exact.push_str(&" ".repeat(MAX_LIST_BYTES - exact.len()));
    assert_eq!(decode::<Listing>(exact.as_bytes())?.entries.len(), 2);
    exact.push(' ');
    assert!(decode::<Listing>(exact.as_bytes()).is_err());
    assert!(decode::<Listing>(raw(MAX_BYTES + 1).as_bytes()).is_err());
    if let Some(dir) = env::var_os("DN7_LIMITS_IN").map(PathBuf::from) {
        let data = fs::read(dir.join("valid/listing.json"))?;
        assert_eq!(data.len(), MAX_LIST_BYTES);
        decode::<Listing>(&data)?;
        let over = fs::read(dir.join("oversize.json"))?;
        assert!(over.len() < MAX_LIST_BYTES);
        assert!(decode::<Listing>(&over).is_err());
    }
    Ok(())
}
