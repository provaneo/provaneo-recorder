//! Reading what AWS's query protocol answers with.
//!
//! IAM does not speak JSON. It answers in XML, with lists wrapped in repeated `<member>`
//! elements, and it has no JSON mode: `Accept: application/json` changes nothing. This
//! was found by running the connector against a local mock, where a read-back that
//! expected JSON quietly found nothing at all, which is exactly the fault a mock run is
//! worth having.
//!
//! The connector stays free of this. It builds a request and reads a `serde_json::Value`,
//! as it does for Okta and for Entra, and the AWS estate client turns the answer into
//! that shape here. Two rules and nothing more:
//!
//! - `<ThingResponse><ThingResult>…` becomes just the contents of the result, because the
//!   envelope says nothing a caller needs. An `<ErrorResponse>` is kept whole, so that
//!   `{"Error": {"Code": …}}` is where the connector already looks for it.
//! - Repeated `<member>` children become a JSON array. That is how the query protocol
//!   writes every list.
//!
//! It is a reader and not a parser: it handles the subset AWS answers with, and says so
//! rather than pretending to be general. Attributes are ignored, because the only one
//! AWS sends is the namespace on the root.

use serde_json::{Map, Value};

/// Reads one query-protocol answer. Returns `Value::Null` for anything it cannot read,
/// which the connector treats as an answer it did not understand rather than as an
/// absence.
pub fn read(xml: &str) -> Value {
    let bytes = xml.as_bytes();
    let mut at = 0usize;
    skip_prologue(bytes, &mut at);
    let Some((name, value)) = element(bytes, &mut at) else {
        return Value::Null;
    };

    // An error envelope is kept whole; a result envelope is unwrapped.
    if name.ends_with("ErrorResponse") {
        return value;
    }
    if let Some(object) = value.as_object() {
        for (key, inner) in object {
            if key.ends_with("Result") {
                return inner.clone();
            }
        }
        // Some operations answer with the envelope and nothing but response metadata.
        if name.ends_with("Response") {
            return value;
        }
    }
    value
}

fn skip_prologue(bytes: &[u8], at: &mut usize) {
    loop {
        skip_space(bytes, at);
        if bytes[*at..].starts_with(b"<?") || bytes[*at..].starts_with(b"<!") {
            while *at < bytes.len() && bytes[*at] != b'>' {
                *at += 1;
            }
            *at += 1;
        } else {
            return;
        }
    }
}

fn skip_space(bytes: &[u8], at: &mut usize) {
    while *at < bytes.len() && bytes[*at].is_ascii_whitespace() {
        *at += 1;
    }
}

/// Reads one element and everything inside it. Returns its name and its value.
fn element(bytes: &[u8], at: &mut usize) -> Option<(String, Value)> {
    skip_space(bytes, at);
    if *at >= bytes.len() || bytes[*at] != b'<' {
        return None;
    }
    *at += 1;
    let name_start = *at;
    while *at < bytes.len() && !matches!(bytes[*at], b' ' | b'>' | b'/') {
        *at += 1;
    }
    let name = String::from_utf8_lossy(&bytes[name_start..*at]).to_string();
    if name.is_empty() {
        return None;
    }

    // Attributes, which are skipped: the only one AWS sends is the namespace. A slash
    // only closes the tag when it is the last character before the bracket, because the
    // namespace is a URL and is full of them.
    while *at < bytes.len() && bytes[*at] != b'>' {
        *at += 1;
    }
    let self_closing = *at > 0 && bytes[*at - 1] == b'/';
    *at += 1;
    if self_closing {
        return Some((name, Value::String(String::new())));
    }

    let mut children: Vec<(String, Value)> = Vec::new();
    let mut text = String::new();
    loop {
        let text_start = *at;
        while *at < bytes.len() && bytes[*at] != b'<' {
            *at += 1;
        }
        text.push_str(&String::from_utf8_lossy(&bytes[text_start..*at]));
        if *at >= bytes.len() {
            break;
        }
        if bytes[*at..].starts_with(b"</") {
            *at += 2;
            while *at < bytes.len() && bytes[*at] != b'>' {
                *at += 1;
            }
            *at += 1;
            break;
        }
        let Some(child) = element(bytes, at) else {
            break;
        };
        children.push(child);
    }

    if children.is_empty() {
        return Some((name, Value::String(unescape(text.trim()))));
    }

    // A list in this protocol is repeated <member> children and nothing else.
    if children.iter().all(|(child, _)| child == "member") {
        let items: Vec<Value> = children.into_iter().map(|(_, value)| value).collect();
        return Some((name, Value::Array(items)));
    }

    let mut object = Map::new();
    for (child, value) in children {
        match object.remove(&child) {
            None => {
                object.insert(child, value);
            }
            // A repeated child that is not <member> still becomes a list rather than
            // losing everything but the last one.
            Some(Value::Array(mut existing)) => {
                existing.push(value);
                object.insert(child, Value::Array(existing));
            }
            Some(first) => {
                object.insert(child, Value::Array(vec![first, value]));
            }
        }
    }
    Some((name, Value::Object(object)))
}

fn unescape(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        // Last, or an escaped ampersand would be re-read as the start of another entity.
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The answer a real IAM `ListAccessKeys` gives, which is the shape the access key
    /// read-back depends on.
    #[test]
    fn reads_a_list_of_access_keys() {
        let xml = r#"<ListAccessKeysResponse xmlns="https://iam.amazonaws.com/doc/2010-05-08/"><ListAccessKeysResult><AccessKeyMetadata><member><UserName>provaneo-key-holder</UserName><AccessKeyId>AKIARZPUZDIKFLVMSMSU</AccessKeyId><Status>Inactive</Status><CreateDate>2026-12-25T05:08:00.422013Z</CreateDate></member></AccessKeyMetadata><IsTruncated>false</IsTruncated></ListAccessKeysResult><ResponseMetadata><RequestId>9o8q</RequestId></ResponseMetadata></ListAccessKeysResponse>"#;
        let value = read(xml);
        let keys = value["AccessKeyMetadata"]
            .as_array()
            .expect("a list of members becomes an array");
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0]["AccessKeyId"], "AKIARZPUZDIKFLVMSMSU");
        assert_eq!(keys[0]["Status"], "Inactive");
        assert_eq!(value["IsTruncated"], "false");
    }

    #[test]
    fn reads_two_members_as_two() {
        let xml = "<ListAccessKeysResponse><ListAccessKeysResult><AccessKeyMetadata>\
                   <member><AccessKeyId>one</AccessKeyId><Status>Active</Status></member>\
                   <member><AccessKeyId>two</AccessKeyId><Status>Inactive</Status></member>\
                   </AccessKeyMetadata></ListAccessKeysResult></ListAccessKeysResponse>";
        let keys = read(xml)["AccessKeyMetadata"].as_array().cloned().unwrap();
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[1]["Status"], "Inactive");
    }

    #[test]
    fn reads_an_empty_list_as_an_empty_string_not_as_a_missing_field() {
        // AWS answers an empty collection as an element with nothing in it. The read-back
        // has to be able to tell that apart from a field it never saw.
        let xml = "<ListAccessKeysResponse><ListAccessKeysResult><AccessKeyMetadata/>\
                   </ListAccessKeysResult></ListAccessKeysResponse>";
        assert_eq!(read(xml)["AccessKeyMetadata"], Value::String(String::new()));
    }

    /// The error envelope is kept whole, because `{"Error": {"Code": …}}` is where the
    /// connector reads the code that decides the reason class.
    #[test]
    fn keeps_an_error_envelope_whole() {
        let xml = r#"<ErrorResponse xmlns="https://iam.amazonaws.com/doc/2010-05-08/"><Error><Type>Sender</Type><Code>NoSuchEntity</Code><Message>The role with name nope cannot be found.</Message></Error><RequestId>abc</RequestId></ErrorResponse>"#;
        let value = read(xml);
        assert_eq!(value["Error"]["Code"], "NoSuchEntity");
        assert_eq!(
            value["Error"]["Message"],
            "The role with name nope cannot be found."
        );
    }

    /// A policy document comes back escaped and URL-encoded. The reader undoes the XML
    /// escaping; the percent encoding is left alone, because whoever compares two policy
    /// documents has to decode them deliberately rather than by accident.
    #[test]
    fn undoes_xml_escaping_and_leaves_percent_encoding_alone() {
        let xml = "<GetRolePolicyResponse><GetRolePolicyResult>\
                   <PolicyDocument>%7B%22Version%22%3A%222012-10-17%22%7D</PolicyDocument>\
                   <RoleName>a &amp; b</RoleName>\
                   <Note>&lt;tag&gt; &quot;quoted&quot; &amp;amp;</Note>\
                   </GetRolePolicyResult></GetRolePolicyResponse>";
        let value = read(xml);
        assert_eq!(
            value["PolicyDocument"],
            "%7B%22Version%22%3A%222012-10-17%22%7D"
        );
        assert_eq!(value["RoleName"], "a & b");
        assert_eq!(value["Note"], "<tag> \"quoted\" &amp;");
    }

    #[test]
    fn a_write_that_answers_with_nothing_but_metadata_is_still_read() {
        let xml = "<PutRolePolicyResponse xmlns=\"https://iam.amazonaws.com/doc/2010-05-08/\">\
                   <ResponseMetadata><RequestId>abc</RequestId></ResponseMetadata>\
                   </PutRolePolicyResponse>";
        assert_eq!(read(xml)["ResponseMetadata"]["RequestId"], "abc");
    }

    #[test]
    fn says_nothing_rather_than_guessing_at_what_it_cannot_read() {
        assert_eq!(read(""), Value::Null);
        assert_eq!(read("not xml at all"), Value::Null);
    }
}
