# Fuzzing JITS-XSLT-Solution

Three starter `cargo-fuzz` targets live here to catch panics, hangs, and unbounded allocations from Phase 1 onward:

- `parse_xml`: feeds arbitrary UTF-8 XML into the `XmlParser` boundary.
- `parse_xpath`: feeds arbitrary XPath 1.0 expressions into `parse_with_limits` with `XPathLimits::secure_defaults()`, and checks that the unabbreviated form of every expression that parses (its `Display` output) parses back to the same tree.
- `compile_xslt`: feeds arbitrary XSLT stylesheets into `Stylesheet::compile` with `EngineConfig::secure_defaults()`.

## Running Locally

```bash
cargo install cargo-fuzz
cargo +nightly fuzz list
cargo +nightly fuzz run parse_xpath -- -max_total_time=30
```
