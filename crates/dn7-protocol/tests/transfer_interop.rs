//! Every published example and independently serialized body is checked.
use dn7_protocol::transfer::v1::{
    self,
    Direction::{Down, Up},
    *,
};
use std::{
    env, fs,
    path::{Path as FsPath, PathBuf},
};

type Test = Result<(), Box<dyn std::error::Error>>;
const ROOT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../contracts/transfer/v1/fixtures"
);
fn roundtrip(file: &str, raw: &[u8]) -> Result<Vec<u8>, v1::Error> {
    match file.split('.').next() {
        Some("create") => encode(&decode::<Create>(raw)?),
        Some("issued") => encode(&decode::<Issued>(raw)?),
        Some("status") => encode(&decode::<Status>(raw)?),
        Some("listing") => encode(&decode::<Listing>(raw)?),
        Some("up") => encode_control(Up, &decode_control(Up, raw)?),
        Some("down") => encode_control(Down, &decode_control(Down, raw)?),
        _ => panic!("unknown transfer fixture class"),
    }
}

#[test]
fn all_original_and_cross_language_bytes_are_checked() -> Test {
    let out = env::var_os("DN7_FILE_RUST_OUT").map(PathBuf::from);
    let incoming = env::var_os("DN7_FILE_RUST_IN").map(PathBuf::from);
    if let Some(dir) = &out {
        fs::create_dir(dir)?;
    }
    for (kind, valid) in [("valid", true), ("invalid", false)] {
        let mut count = 0;
        for file in fs::read_dir(FsPath::new(ROOT).join(kind))? {
            let path = file?.path();
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or("missing name")?;
            let input = fs::read(&path)?;
            let result = roundtrip(name, &input);
            assert_eq!(result.is_ok(), valid, "{kind}/{name}");
            if valid {
                let bytes = result?;
                let original: serde_json::Value = serde_json::from_slice(&input)?;
                assert_eq!(
                    original,
                    serde_json::from_slice::<serde_json::Value>(&bytes)?
                );
                if let Some(dir) = &out {
                    fs::write(dir.join(name), &bytes)?;
                }
                if let Some(dir) = &incoming {
                    let alternate = fs::read(dir.join(name))?;
                    assert_eq!(bytes, roundtrip(name, &alternate)?);
                }
            }
            count += 1;
        }
        assert!(count >= if valid { 16 } else { 40 });
    }
    Ok(())
}

#[test]
fn exact_approval_precedes_credentials_and_noncanonical_endpoints_are_refused() -> Test {
    let raw = fs::read(FsPath::new(ROOT).join("valid/issued.json"))?;
    let issue: Issued = decode(&raw)?;
    let now = "2027-01-01T12:00:29.999Z".parse()?;
    let origin = "https://relay.example.invalid";
    issue.check_destination(origin, Operation::Upload, now)?;
    assert!(
        issue
            .check_destination(origin, Operation::Upload, issue.expires_at)
            .is_err()
    );
    assert!(
        issue
            .check_destination(origin, Operation::Download, now)
            .is_err()
    );
    for other in [
        "https://other.invalid",
        "https://relay.example.invalid:443",
        "http://relay.example.invalid",
    ] {
        assert!(
            issue
                .check_destination(other, Operation::Upload, now)
                .is_err()
        );
    }
    let ticket = issue.ticket.expose();
    assert!(!format!("{issue:?}").contains(ticket));
    assert_eq!(
        Ticket::from_header(&format!("Bearer {ticket}"))?.expose(),
        ticket
    );
    assert!(Ticket::from_header(ticket).is_err());
    assert!(Ticket::from_header(&format!("Bearer {ticket}, Bearer {ticket}")).is_err());
    assert!(!format!("{:?}", "personal/file".parse::<Path>()?).contains("personal"));
    Ok(())
}

#[test]
fn reply_matching_covers_operation_lease_and_sequence_in_addition_to_request_id() -> Test {
    let read = |dir, kind: &str| -> Result<Message, Box<dyn std::error::Error>> {
        Ok(decode_control(
            dir,
            &fs::read(FsPath::new(ROOT).join(format!("valid/{kind}.json")))?,
        )?)
    };
    let redemption = read(Up, "up.redeem")?;
    let mut accepted = read(Down, "down.granted")?;
    assert!(accepted.is_reply_to(&redemption));
    if let Body::Granted(g) = &mut accepted.body {
        g.operation = Operation::List;
    }
    assert!(!accepted.is_reply_to(&redemption));
    let mut ack = read(Down, "down.recorded")?;
    let progress = read(Up, "up.report")?;
    assert!(ack.is_reply_to(&progress));
    if let Body::Recorded(p) = &mut ack.body {
        p.cleanup_pending = !p.cleanup_pending;
    }
    assert!(!ack.is_reply_to(&progress));
    let mut renewal = read(Down, "down.renewed")?;
    let lease = read(Up, "up.renew")?;
    assert!(renewal.is_reply_to(&lease));
    if let Body::Renewed(r) = &mut renewal.body {
        r.lease_id = "f219678e-9964-46b4-a663-0125e54335b9".parse()?;
    }
    assert!(!renewal.is_reply_to(&lease));
    assert!(!read(Down, "down.revoked")?.is_reply_to(&lease));
    assert!(encode_control(Down, &progress).is_err());
    Ok(())
}

#[test]
fn sizes_are_bounded_and_paths_are_never_decoded() -> Test {
    assert_eq!(
        decode::<Create>(&vec![b' '; MAX_BYTES + 1]),
        Err(Error::Oversize)
    );
    assert_eq!(
        decode::<Listing>(&vec![b' '; MAX_LIST_BYTES + 1]),
        Err(Error::Oversize)
    );
    assert_eq!("a/%2Fb".parse::<Path>()?.as_str(), "a/%2Fb");
    assert!("名".repeat(85).parse::<Path>().is_ok());
    assert!("名".repeat(86).parse::<Path>().is_err());
    let mut listing: Listing = decode(&fs::read(FsPath::new(ROOT).join("valid/listing.json"))?)?;
    listing.entries = (0..MAX_ENTRIES)
        .map(|n| {
            Ok(Entry {
                name: format!("file-{n}").parse()?,
                kind: EntryKind::Directory,
                bytes: None,
            })
        })
        .collect::<Result<_, v1::Error>>()?;
    let wire = encode(&listing)?;
    assert!(wire.len() > MAX_BYTES);
    assert_eq!(decode::<Listing>(&wire)?, listing);
    listing.entries.push(Entry {
        name: "extra".parse()?,
        kind: EntryKind::Directory,
        bytes: None,
    });
    assert!(encode(&listing).is_err());
    assert!(decode::<Listing>(&serde_json::to_vec(&listing)?).is_err());
    Ok(())
}
