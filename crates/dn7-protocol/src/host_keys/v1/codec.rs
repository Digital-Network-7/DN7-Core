use super::{Action, Decision, Error, MAX_BYTES, Review, State, Target};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

fn object<'a, T: Deserialize<'a>>(bytes: &'a [u8]) -> Result<T, Error> {
    if bytes.len() > MAX_BYTES {
        return Err(Error::Oversize);
    }
    if !bytes.trim_ascii_start().starts_with(b"{") {
        return Err(Error::Invalid);
    }
    serde_json::from_slice(bytes).map_err(|_| Error::Invalid)
}

fn encode(value: impl Serialize) -> Result<Vec<u8>, Error> {
    let bytes = serde_json::to_vec(&value).map_err(|_| Error::Invalid)?;
    if bytes.len() > MAX_BYTES {
        return Err(Error::Oversize);
    }
    Ok(bytes)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Record<'a> {
    version: u64,
    state: String,
    source: String,
    #[serde(borrow)]
    target: &'a RawValue,
    #[serde(borrow)]
    previous: &'a RawValue,
}

/// Parse the original response bytes. A missing previous field differs from
/// an explicit null. Nested profiles are decoded directly from object bytes.
pub fn decode_review(bytes: &[u8]) -> Result<Review, Error> {
    let record: Record<'_> = object(bytes)?;
    if record.source != "operator" {
        return Err(Error::Invalid);
    }
    let state = match record.state.as_str() {
        "pending" => State::Pending,
        "changed" => State::Changed,
        "trusted" => State::Trusted,
        "revoked" => State::Revoked,
        _ => return Err(Error::Invalid),
    };
    let review = Review {
        version: record.version,
        state,
        target: object(record.target.get().as_bytes())?,
        previous: match record.previous.get() {
            "null" => None,
            raw => Some(object(raw.as_bytes())?),
        },
    };
    review.validate()?;
    Ok(review)
}

/// Encode a verified structure with its explicit operator provenance.
pub fn encode_review(review: &Review) -> Result<Vec<u8>, Error> {
    #[derive(Serialize)]
    struct View<'a> {
        version: u64,
        state: State,
        source: &'static str,
        target: &'a Target,
        previous: &'a Option<Target>,
    }
    review.validate()?;
    encode(View {
        version: review.version,
        state: review.state,
        source: "operator",
        target: &review.target,
        previous: &review.previous,
    })
}

/// Parse a decision. Authorization and If-Match must be checked independently.
pub fn decode_decision(bytes: &[u8]) -> Result<Decision, Error> {
    #[derive(Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Input<'a> {
        action: String,
        #[serde(borrow)]
        target: &'a RawValue,
    }
    let input: Input<'_> = object(bytes)?;
    let action = match input.action.as_str() {
        "confirm" => Action::Confirm,
        "revoke" => Action::Revoke,
        _ => return Err(Error::Invalid),
    };
    let target: Target = object(input.target.get().as_bytes())?;
    target.validate()?;
    Ok(Decision { action, target })
}

/// Serialize the exact profile that the owner reviewed.
pub fn encode_decision(decision: &Decision) -> Result<Vec<u8>, Error> {
    decision.target.validate()?;
    encode(decision)
}
