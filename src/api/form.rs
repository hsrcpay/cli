//! A `multipart/form-data` body. Pure: the boundary is given, so a repeated request is byte for byte the same.

/// Text fields and one file.
#[derive(Clone, Debug)]
pub struct Form {
    pub fields: Vec<(String, String)>,
    pub file: FilePart,
}

#[derive(Clone, Debug)]
pub struct FilePart {
    pub field: String,
    pub name: String,
    pub content_type: &'static str,
    pub bytes: Vec<u8>,
}

impl Form {
    /// The content type of the request and its body.
    pub fn encode(&self, boundary: &str) -> (String, Vec<u8>) {
        let mut body = Vec::new();
        for (name, value) in &self.fields {
            let head = format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"\r\n\r\n", quoted(name));
            body.extend_from_slice(head.as_bytes());
            body.extend_from_slice(value.as_bytes());
            body.extend_from_slice(b"\r\n");
        }
        let head = format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{}\"; filename=\"{}\"\r\nContent-Type: {}\r\n\r\n",
            quoted(&self.file.field),
            quoted(&self.file.name),
            self.file.content_type
        );
        body.extend_from_slice(head.as_bytes());
        body.extend_from_slice(&self.file.bytes);
        body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
        (format!("multipart/form-data; boundary={boundary}"), body)
    }
}

/// A quoted header value cannot end early or start a new line.
fn quoted(text: &str) -> String {
    text.replace('"', "%22").replace('\r', "%0D").replace('\n', "%0A")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_then_the_file() {
        let file = FilePart { field: "file".into(), name: "a\"\r\n.pdf".into(), content_type: "x/y", bytes: vec![1] };
        let (content_type, body) = Form { fields: vec![("ask".into(), "id".into())], file }.encode("B");
        assert_eq!(content_type, "multipart/form-data; boundary=B");
        let text = String::from_utf8(body).unwrap();
        assert!(text.starts_with("--B\r\nContent-Disposition: form-data; name=\"ask\"\r\n\r\nid\r\n--B\r\n"));
        assert!(text.contains("filename=\"a%22%0D%0A.pdf\"\r\nContent-Type: x/y\r\n\r\n\u{1}\r\n--B--\r\n"));
    }
}
