#![no_main]

use jits_xslt_tree::{Document, TreeError, XmlParser};
use libfuzzer_sys::fuzz_target;

struct StubParser;

impl XmlParser for StubParser {
    fn parse(&self, _xml: &str) -> Result<Document, TreeError> {
        Err(TreeError::NotImplemented)
    }
}

fuzz_target!(|data: &[u8]| {
    if let Ok(xml) = std::str::from_utf8(data) {
        let _ = StubParser.parse(xml);
    }
});
