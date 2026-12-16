# Fuzzing JITS-XSLT-Solution

Five `cargo-fuzz` / libFuzzer targets live here to catch panics, hangs, and unbounded allocations across every parsing and evaluation boundary:

- `parse_xml`: feeds arbitrary UTF-8 XML (seeded with real-world and hostile XML fixtures) into `XmlRsParser::with_secure_defaults()`.
- `parse_xpath`: feeds arbitrary XPath 1.0 expressions into `parse_with_limits` with `XPathLimits::secure_defaults()`, and verifies that the unabbreviated `Display` output round-trips to an identical AST.
- `eval_xpath`: evaluates fuzzed XPath 1.0 expressions against a parsed XML document under `EvalLimits::secure_defaults()`.
- `compile_xslt`: feeds arbitrary XSLT stylesheets into `Stylesheet::compile` with `EngineConfig::secure_defaults()`.
- `transform_xslt`: compiles and executes fuzzed stylesheets and XML inputs end-to-end with `EngineConfig::secure_defaults()`.

## Running Locally

```bash
cargo install cargo-fuzz --locked
cargo +nightly fuzz list
cargo +nightly fuzz run parse_xml -- -max_total_time=30
```

All five targets also run automatically every night via `.github/workflows/fuzz-nightly.yml`.

## OSS-Fuzz Onboarding (`fuzz/oss-fuzz/`)

Ready-to-submit Google [OSS-Fuzz](https://github.com/google/oss-fuzz) integration files live in `fuzz/oss-fuzz/` (`project.yaml`, `Dockerfile`, and `build.sh`). To verify the OSS-Fuzz build locally with Docker before opening a PR against `google/oss-fuzz` under `projects/jits-xslt-solution/`:

```bash
git clone --depth 1 https://github.com/google/oss-fuzz.git /tmp/oss-fuzz
mkdir -p /tmp/oss-fuzz/projects/jits-xslt-solution
cp fuzz/oss-fuzz/* /tmp/oss-fuzz/projects/jits-xslt-solution/
python3 /tmp/oss-fuzz/infra/helper.py build_image jits-xslt-solution
python3 /tmp/oss-fuzz/infra/helper.py build_fuzzers jits-xslt-solution
python3 /tmp/oss-fuzz/infra/helper.py check_build jits-xslt-solution
```
