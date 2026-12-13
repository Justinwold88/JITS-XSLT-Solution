# Adversarial XML Security Suite

Hostile and malformed XML 1.0 inputs used to harden the `xml` crate (v1.4, the xml-rs project) behind `XmlRsParser` in `jits-xslt-tree`, and to seed `fuzz/fuzz_targets/parse_xml.rs`.

Every file in `tests/security/xml/` **must** be rejected with a typed `TreeError` within strict time and memory bounds (zero panics, zero hangs, zero external I/O).

| Fixture | Threat / XML 1.0 Violation |
| :--- | :--- |
| `01-xxe-system.xml` | External SYSTEM entity file-read attempt (XXE) |
| `02-xxe-public.xml` | External PUBLIC DTD/entity reference attempt |
| `03-billion-laughs.xml` | Exponential internal entity expansion (Billion Laughs DoS) |
| `04-quadratic-blowup.xml` | Quadratic internal entity expansion blowup |
| `05-deep-nesting.xml` | Deeply nested elements (600 levels, exceeding max_depth=256) |
| `06-duplicate-attr.xml` | Duplicate local attribute name |
| `07-duplicate-ns-attr.xml` | Duplicate namespace-resolved attribute across two prefixes |
| `08-illegal-comment-dash.xml` | Illegal double-hyphen (--) inside XML comment |
| `09-illegal-null-char-ref.xml` | Illegal XML 1.0 null character reference (&#0;) |
| `10-unbound-prefix.xml` | Unbound XML namespace prefix |
| `11-multi-root.xml` | Multiple top-level root elements |
| `12-invalid-xml-ns-rebind.xml` | Illegal rebinding of reserved xml prefix |

`crates/jits-xslt-tree/tests/security_suite.rs` parses each fixture with `XmlRsParser::with_secure_defaults()` and checks the kind of rejection: `ExternalEntityForbidden` (01), `ExternalDtdForbidden` (02), `LimitExceeded` (03–05), and a positioned `ParseError` or `DuplicateAttribute` for the well-formedness violations (06–12).
