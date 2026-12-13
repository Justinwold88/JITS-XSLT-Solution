#![no_main]

use jits_xslt_tree::{XmlParser, XmlRsParser};
use jits_xslt_xpath::{
    evaluate, parse_with_limits, Context, EvalLimits, Namespaces, Value, Variables, XPathLimits,
};
use libfuzzer_sys::fuzz_target;

const DEFAULT_XML: &str = r#"<?xml version="1.0"?>
<root xmlns="urn:default" xmlns:a="urn:a" id="r0">
  <!-- comment -->
  <?pi target-data?>
  <a:item id="1" a:kind="first">alpha<b>beta</b></a:item>
  <item id="2" kind="second">42</item>
  <empty/>
</root>"#;

fuzz_target!(|data: &[u8]| {
    let (xml, xpath) = match data.iter().position(|&b| b == 0) {
        Some(sep) => {
            let Ok(x) = std::str::from_utf8(&data[..sep]) else {
                return;
            };
            let Ok(p) = std::str::from_utf8(&data[sep + 1..]) else {
                return;
            };
            (x, p)
        }
        None => {
            let Ok(p) = std::str::from_utf8(data) else {
                return;
            };
            (DEFAULT_XML, p)
        }
    };

    let Ok(doc) = XmlRsParser::with_secure_defaults().parse(xml) else {
        return;
    };
    let Ok(expr) = parse_with_limits(xpath, XPathLimits::secure_defaults()) else {
        return;
    };

    let mut ns = Namespaces::new();
    ns.insert("a", "urn:a");
    ns.insert("d", "urn:default");

    let mut vars = Variables::new();
    vars.insert("n", Value::Number(2.0));
    vars.insert("s", Value::String("alpha".to_owned()));
    vars.insert("b", Value::Boolean(true));

    let limits = EvalLimits {
        max_steps: 10_000,
        max_node_set_size: 4_096,
        max_depth: 128,
    };

    let ctx = Context::new(&doc)
        .with_namespaces(&ns)
        .with_variables(&vars)
        .with_limits(limits);

    if let Ok(value) = evaluate(&expr, &ctx) {
        if let Value::NodeSet(nodes) = &value {
            // Evaluator invariant: every returned node-set is strictly sorted
            // in (DocId, NodeId) order with no duplicates.
            assert!(
                nodes.windows(2).all(|w| w[0] < w[1]),
                "node-set not strictly sorted and deduplicated for {xpath:?}"
            );
        }
        let _ = value.to_boolean();
        let _ = value.to_number(&doc);
        let _ = value.to_string(&doc);
    }
});
