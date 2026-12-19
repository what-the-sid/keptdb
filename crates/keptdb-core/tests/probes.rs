//! Facts that check themselves against the file they came from.
//!
//! The last test is a measurement: a small project is changed step by step
//! (edits, a branch switch and back, a rename, a deleted file) and after
//! each step the stored facts are compared with what the files really say,
//! once for plain facts and once for facts with probes.
//!     cargo test -p keptdb-core --test probes -- --nocapture

use keptdb_core::{infer_pattern, Cardinality, Checked, NewFact, ProbeState, Status, Store, Trust};
use std::path::PathBuf;

struct Project(PathBuf);
impl Project {
    fn new(name: &str) -> Project {
        let dir = std::env::temp_dir().join(format!("keptdb-probes-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        Project(dir)
    }
    fn write(&self, path: &str, text: &str) {
        std::fs::write(self.0.join(path), text).unwrap();
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn store() -> Store {
    let store = Store::open_in_memory().unwrap();
    for name in ["api_port", "test_runner", "database"] {
        store.define_attribute(name, Cardinality::One, "").unwrap();
    }
    store.define_attribute("uses", Cardinality::Many, "").unwrap();
    store
}

fn put(store: &mut Store, attribute: &str, value: &str, trust: Trust) {
    store.put_with(NewFact { subject: "orion", attribute, value, valid_from: 10, trust, source: "user" }).unwrap();
}

fn value(store: &Store, attribute: &str) -> String {
    store.fact("orion", attribute).unwrap().values().first().map(|v| v.to_string()).unwrap_or_default()
}

#[test]
fn a_pattern_is_worked_out_from_one_example() {
    let cases = [
        ("// config\nexport const PORT = 8080;\n", "8080", "export const PORT = 9090;", "9090"),
        ("server:\n  port: 8080\n  host: local\n", "8080", "port:   3000", "3000"),
        ("{\n  \"scripts\": { \"test\": \"jest\" }\n}", "jest", "  \"scripts\": { \"test\": \"vitest --run\" }", "vitest --run"),
        ("NODE_ENV=dev\nDATABASE=postgres\n", "postgres", "DATABASE=sqlite", "sqlite"),
        ("[package]\nedition = \"2021\"\n", "2021", "edition = \"2024\"", "2024"),
        ("FROM node:22-alpine\n", "node:22-alpine", "FROM node:24-slim", "node:24-slim"),
        ("timeout = 2.5\n", "2.5", "timeout = 10", "10"),
    ];
    for (content, value, changed_line, changed_value) in cases {
        let pattern = infer_pattern(content, value).unwrap_or_else(|e| panic!("{value}: {e}"));
        let regex = regex::Regex::new(&pattern).unwrap();
        assert_eq!(&regex.captures(content).unwrap()[1], value, "{pattern}");
        // The same pattern reads the new value after the line is edited.
        assert_eq!(&regex.captures(changed_line).unwrap_or_else(|| panic!("{pattern} on {changed_line}"))[1], changed_value, "{pattern}");
    }
    // No guess when the example does not single out one place.
    // A longer name that ends the same way is another thing.
    let pattern = infer_pattern("PORT = 8080\n", "8080").unwrap();
    assert!(!regex::Regex::new(&pattern).unwrap().is_match("API_PORT = 7000"));
    assert!(infer_pattern("a = 8080\nb = 8080\n", "8080").unwrap_err().to_string().contains("appears 2 times"));
    assert!(infer_pattern("port = 18080\n", "8080").unwrap_err().to_string().contains("not in the file"));
    assert!(infer_pattern("  8080\n", "8080").unwrap_err().to_string().contains("nothing on the line names"));
}

#[test]
fn a_changed_file_becomes_a_new_fact_and_the_old_value_is_kept() {
    let p = Project::new("change");
    p.write("src/config.ts", "export const PORT = 8080;\n");
    let mut store = store();
    put(&mut store, "api_port", "8080", Trust::User);
    let probe = store.attach_probe("orion", "api_port", "src/config.ts", None, &p.0, 20).unwrap();
    assert_eq!((probe.pattern.as_str(), probe.trust, probe.state), (r"\bexport\s*const\s*PORT\s*=\s*(-?\d+(?:\.\d+)?)", Trust::User, ProbeState::Ok));

    // Nothing changed: nothing is parsed, nothing is written.
    assert_eq!(store.check_probes(&p.0, 30).unwrap()[0].outcome, Checked::Unchanged);

    p.write("src/config.ts", "export const PORT = 9090;\n");
    let checked = store.check_probes(&p.0, 40).unwrap();
    assert_eq!(checked[0].outcome, Checked::Changed { from: Some("8080".into()), to: "9090".into(), held: false });
    // Believed, not held: the file speaks with the trust of the fact it was attached to.
    let now = store.fact("orion", "api_port").unwrap();
    assert_eq!((now.status, now.values(), now.facts[0].source.as_str(), now.facts[0].valid_from), (Status::Found, vec!["9090"], "read from src/config.ts", 40));
    assert_eq!(store.fact_at("orion", "api_port", 30).unwrap().values(), ["8080"]);

    // An edit elsewhere in the file confirms the value without writing a fact.
    p.write("src/config.ts", "// the api\nexport const PORT   =   9090;\n");
    assert_eq!(store.check_probes(&p.0, 50).unwrap()[0].outcome, Checked::Confirmed);
    assert_eq!(store.fact("orion", "api_port").unwrap().facts[0].valid_from, 40);
}

#[test]
fn a_file_version_seen_before_is_not_parsed_again() {
    let p = Project::new("revisit");
    let (main, feature) = ("export const PORT = 8080;\n", "export const PORT = 3000;\n");
    p.write("src/config.ts", main);
    let mut store = store();
    put(&mut store, "api_port", "8080", Trust::User);
    store.attach_probe("orion", "api_port", "src/config.ts", None, &p.0, 20).unwrap();
    let mut reused = Vec::new();
    for (step, content) in [feature, main, feature, main].into_iter().enumerate() {
        p.write("src/config.ts", content); // a branch switch
        let checked = store.check_probes(&p.0, 30 + step as i64).unwrap().remove(0);
        reused.push(checked.reused);
        assert_eq!(value(&store, "api_port"), if content == main { "8080" } else { "3000" });
    }
    // The first sight of each version is parsed; every return to it is not.
    assert_eq!(reused, [false, true, true, true]);
}

#[test]
fn what_cannot_be_read_is_reported_and_the_fact_is_left_alone() {
    let p = Project::new("unreadable");
    p.write("src/config.ts", "export const PORT = 8080;\n");
    let mut store = store();
    put(&mut store, "api_port", "8080", Trust::User);
    store.attach_probe("orion", "api_port", "src/config.ts", None, &p.0, 20).unwrap();

    p.write("src/config.ts", "export const API_PORT = 9090;\n"); // renamed: the pattern no longer fits
    assert_eq!(store.check_probes(&p.0, 30).unwrap()[0].outcome, Checked::Unreadable(ProbeState::NoMatch));
    assert_eq!(value(&store, "api_port"), "8080");
    assert_eq!(store.probes().unwrap()[0].problem().unwrap(), "src/config.ts no longer says it the way it did");

    std::fs::remove_file(p.0.join("src/config.ts")).unwrap();
    assert_eq!(store.check_probes(&p.0, 40).unwrap()[0].outcome, Checked::Unreadable(ProbeState::Missing));
    assert_eq!(store.probes().unwrap()[0].problem().unwrap(), "src/config.ts no longer exists");

    // It recovers by itself when the file says it the old way again.
    p.write("src/config.ts", "export const PORT = 7000;\n");
    assert_eq!(store.check_probes(&p.0, 50).unwrap()[0].outcome, Checked::Changed { from: Some("8080".into()), to: "7000".into(), held: false });
    assert_eq!(store.probes().unwrap()[0].problem(), None);
}

#[test]
fn a_probe_needs_a_single_value_a_real_file_and_something_to_go_on() {
    let p = Project::new("rules");
    p.write("src/config.ts", "export const PORT = 8080;\n");
    let mut store = store();
    let err = |r: keptdb_core::Result<keptdb_core::Probe>| r.unwrap_err().to_string();
    assert!(err(store.attach_probe("orion", "api_port", "src/config.ts", None, &p.0, 1)).contains("nothing is recorded"));
    assert!(err(store.attach_probe("orion", "uses", "src/config.ts", Some("(x)"), &p.0, 1)).contains("holds several values"));
    assert!(err(store.attach_probe("orion", "nope", "src/config.ts", Some("(x)"), &p.0, 1)).contains("not an attribute"));
    assert!(err(store.attach_probe("orion", "api_port", "../config.ts", Some("(x)"), &p.0, 1)).contains("not a path inside"));
    assert!(err(store.attach_probe("orion", "api_port", "src/none.ts", Some("(x)"), &p.0, 1)).contains("no readable file"));
    assert!(err(store.attach_probe("orion", "api_port", "src/config.ts", Some("PORT = \\d+"), &p.0, 1)).contains("needs one group"));
    assert!(err(store.attach_probe("orion", "api_port", "src/config.ts", Some("HOST = (\\w+)"), &p.0, 1)).contains("finds nothing"));
    assert!(store.probes().unwrap().is_empty());

    // A pattern and nothing recorded: the file gives the first value, as a tool's reading.
    let probe = store.attach_probe("orion", "api_port", "src/config.ts", Some(r"PORT = (\d+)"), &p.0, 5).unwrap();
    assert_eq!((value(&store, "api_port").as_str(), probe.trust), ("8080", Trust::Tool));
    assert!(store.detach_probe("orion", "api_port").unwrap() && store.probes().unwrap().is_empty());
    assert_eq!(value(&store, "api_port"), "8080");
}

/// One step of the project's life: the files as they are after it.
struct Step {
    what: &'static str,
    config: Option<&'static str>,
    package: &'static str,
    env: Option<&'static str>,
    /// What is really true: port, test runner, database. "" where the file no longer says.
    truth: [&'static str; 3],
}

const CONFIG_8080: &str = "export const PORT = 8080;\nexport const HOST = 'localhost';\n";
const CONFIG_9090: &str = "export const PORT = 9090;\nexport const HOST = 'localhost';\n";
const JEST: &str = "{\n  \"name\": \"orion\",\n  \"scripts\": { \"test\": \"jest\" }\n}\n";
const VITEST: &str = "{\n  \"name\": \"orion\",\n  \"scripts\": { \"test\": \"vitest\" }\n}\n";

fn steps() -> Vec<Step> {
    let s = |what, config, package, env, truth| Step { what, config, package, env, truth };
    vec![
        s("port changed to 9090", Some(CONFIG_9090), JEST, Some("DATABASE=postgres\n"), ["9090", "jest", "postgres"]),
        s("a comment added to the config", Some("// api settings\nexport const PORT = 9090;\nexport const HOST = 'localhost';\n"), JEST, Some("DATABASE=postgres\n"), ["9090", "jest", "postgres"]),
        s("the config reformatted", Some("export const PORT=9090;\nexport const HOST='localhost';\n"), JEST, Some("DATABASE=postgres\n"), ["9090", "jest", "postgres"]),
        s("switched to an old branch", Some(CONFIG_8080), JEST, Some("DATABASE=postgres\n"), ["8080", "jest", "postgres"]),
        s("switched back", Some("export const PORT=9090;\nexport const HOST='localhost';\n"), JEST, Some("DATABASE=postgres\n"), ["9090", "jest", "postgres"]),
        s("tests moved to vitest", Some(CONFIG_9090), VITEST, Some("DATABASE=postgres\n"), ["9090", "vitest", "postgres"]),
        s("database moved to sqlite", Some(CONFIG_9090), VITEST, Some("NODE_ENV=dev\nDATABASE=sqlite\n"), ["9090", "vitest", "sqlite"]),
        s("a dependency added", Some(CONFIG_9090), "{\n  \"name\": \"orion\",\n  \"scripts\": { \"test\": \"vitest\" },\n  \"dependencies\": { \"zod\": \"4\" }\n}\n", Some("NODE_ENV=dev\nDATABASE=sqlite\n"), ["9090", "vitest", "sqlite"]),
        s("PORT renamed to API_PORT", Some("export const API_PORT = 9090;\n"), VITEST, Some("NODE_ENV=dev\nDATABASE=sqlite\n"), ["9090", "vitest", "sqlite"]),
        s("port changed under its new name", Some("export const API_PORT = 7000;\n"), VITEST, Some("NODE_ENV=dev\nDATABASE=sqlite\n"), ["7000", "vitest", "sqlite"]),
        s("the env file deleted", Some("export const API_PORT = 7000;\n"), VITEST, None, ["7000", "vitest", ""]),
        s("the config file deleted", None, VITEST, None, ["", "vitest", ""]),
    ]
}

#[test]
fn measured_plain_facts_against_facts_with_probes() {
    let p = Project::new("measure");
    let files = [("src/config.ts", CONFIG_8080), ("package.json", JEST), (".env", "DATABASE=postgres\n")];
    for (path, text) in files {
        p.write(path, text);
    }
    let attributes = ["api_port", "test_runner", "database"];
    let (mut plain, mut probed) = (store(), store());
    for (attribute, value) in attributes.iter().zip(["8080", "jest", "postgres"]) {
        put(&mut plain, attribute, value, Trust::User);
        put(&mut probed, attribute, value, Trust::User);
    }
    for (attribute, (path, _)) in attributes.iter().zip(files) {
        probed.attach_probe("orion", attribute, path, None, &p.0, 20).unwrap();
    }

    // right: the stored value is what the file says.
    // warned: it is not, or cannot be checked, and the store says so.
    // silently wrong: it is not, and nothing says so.
    let (mut plain_right, mut plain_wrong) = (0, 0);
    let (mut right, mut warned, mut wrong) = (0, 0, 0);
    let (mut parsed, mut reused, mut skipped) = (0, 0, 0);
    let steps = steps();
    for (i, step) in steps.iter().enumerate() {
        for (path, content) in [("src/config.ts", step.config), ("package.json", Some(step.package)), (".env", step.env)] {
            match content {
                Some(text) => p.write(path, text),
                None => {
                    let _ = std::fs::remove_file(p.0.join(path));
                }
            }
        }
        for checked in probed.check_probes(&p.0, 100 + i as i64).unwrap() {
            match (&checked.outcome, checked.reused) {
                (Checked::Unchanged, _) => skipped += 1,
                (_, true) => reused += 1,
                (Checked::Unreadable(ProbeState::Missing), _) => {}
                _ => parsed += 1,
            }
        }
        let problems = probed.probes().unwrap();
        for (attribute, truth) in attributes.iter().zip(step.truth) {
            if value(&plain, attribute) == truth {
                plain_right += 1;
            } else {
                plain_wrong += 1;
            }
            let flagged = problems.iter().any(|probe| probe.attribute == *attribute && probe.problem().is_some());
            match (value(&probed, attribute) == truth, flagged) {
                (true, false) => right += 1,
                (_, true) => warned += 1,
                (false, false) => {
                    wrong += 1;
                    println!("  silently wrong after '{}': {attribute}", step.what);
                }
            }
        }
    }
    let total = steps.len() * attributes.len();
    println!("{} steps, {} facts, {total} readings", steps.len(), attributes.len());
    println!("plain facts:       {plain_right} right, {plain_wrong} silently wrong");
    println!("facts with probes: {right} right, {warned} warned, {wrong} silently wrong");
    println!("probe runs: {parsed} parsed, {reused} reused from an earlier reading, {skipped} skipped (file unchanged)");
    assert_eq!((plain_right, plain_wrong), (12, 24));
    assert_eq!((right, warned, wrong), (30, 6, 0));
    assert_eq!((parsed, reused, skipped), (8, 5, 20));
    // The history holds every value the port really had, in order.
    let history: Vec<String> = probed.history("orion", "api_port").unwrap().into_iter().map(|f| f.value).collect();
    assert_eq!(history, ["8080", "9090", "8080", "9090"]);
}
