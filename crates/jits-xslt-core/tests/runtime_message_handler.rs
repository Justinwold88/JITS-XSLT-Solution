//! `xsl:message` output through `TransformOptions::message_handler`. Each
//! message reaches the handler as an XML fragment with no XML declaration,
//! so element markup in the message survives.

use std::cell::RefCell;

use jits_xslt_core::{EngineConfig, Stylesheet, TransformOptions, XsltError};

const XSL_NS: &str = "http://www.w3.org/1999/XSL/Transform";

fn compile(template: &str) -> Stylesheet {
    let xsl = format!(
        r#"<xsl:stylesheet version="1.0" xmlns:xsl="{XSL_NS}">
             <xsl:output method="text"/>
             <xsl:template match="/">{template}</xsl:template>
           </xsl:stylesheet>"#
    );
    Stylesheet::compile(&xsl, &EngineConfig::secure_defaults()).expect("stylesheet compiles")
}

/// Runs `template` and returns the transform result and every message.
fn run(template: &str) -> (Result<String, XsltError>, Vec<String>) {
    let stylesheet = compile(template);
    let messages = RefCell::new(Vec::new());
    let handler = |message: &str| messages.borrow_mut().push(message.to_owned());
    let options = TransformOptions::new().with_message_handler(&handler);
    let result = stylesheet.transform_with_options("<doc/>", &options);
    (result, messages.into_inner())
}

/// A text message reaches the handler as is.
#[test]
fn text_message_reaches_handler() {
    let (result, messages) = run(r#"<xsl:message>hello</xsl:message>out"#);
    assert_eq!(result.unwrap(), "out");
    assert_eq!(messages, ["hello"]);
}

/// message-0202 style: element markup in the message is kept.
#[test]
fn element_markup_is_serialized() {
    let (_, messages) = run(r#"<xsl:message><a>This is an error message.</a></xsl:message>"#);
    assert_eq!(messages, ["<a>This is an error message.</a>"]);
}

/// version-017 style: an empty element with an attribute, then text.
#[test]
fn empty_element_and_text_are_serialized() {
    let (_, messages) = run(r#"<xsl:message><b id="3"/>Another message</xsl:message>"#);
    assert_eq!(messages, [r#"<b id="3"/>Another message"#]);
}

/// Each message is a separate call, in the order the stylesheet runs them.
#[test]
fn messages_arrive_in_order() {
    let (_, messages) = run(r#"<xsl:message>one</xsl:message><xsl:message>two</xsl:message>"#);
    assert_eq!(messages, ["one", "two"]);
}

/// Text is escaped as XML, because the message is an XML fragment.
#[test]
fn special_characters_are_escaped() {
    let (_, messages) = run(r#"<xsl:message>a &lt; b &amp; c</xsl:message>"#);
    assert_eq!(messages, ["a &lt; b &amp; c"]);
}

/// With `terminate="yes"`, the handler gets the message before the
/// transformation stops, and the error still carries the message text.
#[test]
fn terminating_message_reaches_handler_first() {
    let (result, messages) = run(r#"<xsl:message terminate="yes"><a>stop</a></xsl:message>"#);
    assert_eq!(messages, ["<a>stop</a>"]);
    assert!(
        matches!(&result, Err(XsltError::Terminated(text)) if text == "stop"),
        "got {result:?}"
    );
}

/// Without a handler, messages are discarded and the output is unchanged.
#[test]
fn no_handler_discards_messages() {
    let stylesheet = compile(r#"<xsl:message>hello</xsl:message>out"#);
    assert!(TransformOptions::new().message_handler.is_none());
    assert_eq!(stylesheet.transform("<doc/>").unwrap(), "out");
}
