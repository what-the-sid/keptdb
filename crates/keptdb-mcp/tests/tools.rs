//! The agent tools, called directly and through the server process.

use keptdb_extract::{Catalogue, Model, Scripted};
use keptdb_mcp::{date_to_ms, definitions, ms_to_date, spawn_reader, Tools};
use keptdb_search::{Engine, HashEmbedder};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

struct Temp(PathBuf);
impl Temp {
    fn new(name: &str) -> Temp {
        let t = Temp(std::env::temp_dir().join(format!("keptdb-mcp-{name}-{}.db", std::process::id())));
        t.clean();
        t
    }
    fn clean(&self) {
        for ext in ["", "-wal", "-shm"] {
            let _ = std::fs::remove_file(format!("{}{ext}", self.0.display()));
        }
        let _ = std::fs::remove_dir_all(format!("{}.vectors", self.0.display()));
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        self.clean();
    }
}

fn tools(t: &Temp) -> Tools {
    Tools::new(Engine::open(&t.0, Box::new(HashEmbedder::default())).unwrap())
}

fn ok(t: &mut Tools, name: &str, args: Value) -> Value {
    t.call(name, &args).unwrap_or_else(|e| panic!("{name} failed: {e}"))
}

#[test]
fn dates_convert_both_ways() {
    assert_eq!(date_to_ms("1970-01-01"), Some(0));
    assert_eq!(date_to_ms("2026-12-19T10:00:00Z"), Some(1_797_638_400_000));
    for date in ["2024-02-29", "2026-03-14", "1999-12-31", "2100-01-01"] {
        assert_eq!(ms_to_date(date_to_ms(date).unwrap()), date);
    }
    assert_eq!(date_to_ms("14 March"), None);
}

#[test]
fn every_tool_has_a_description_and_a_schema() {
    let defs = definitions();
    let names: Vec<&str> = defs.as_array().unwrap().iter().map(|d| d["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["store", "search", "grep", "read", "fact", "ask", "timeline", "resolve", "undo", "forget"]);
    for d in defs.as_array().unwrap() {
        assert!(d["description"].as_str().unwrap().len() > 40);
        assert_eq!(d["inputSchema"]["type"], "object");
    }
}

#[test]
fn a_fact_needs_a_catalogued_attribute_and_the_error_says_how_to_add_one() {
    let t = Temp::new("catalogue");
    let mut tools = tools(&t);
    let e = tools.call("store", &json!({ "subject": "Asha", "attribute": "lives_in", "value": "Kochi" })).unwrap_err();
    assert!(e.contains("not in the catalogue") && e.contains("cardinality"), "{e}");
    let r = ok(&mut tools, "store", json!({ "subject": "Asha", "attribute": "lives_in", "value": "Kochi", "cardinality": "one",
        "definition": "the city the person lives in", "valid_from": "2024-01-10", "source": "chat", "trust": "user" }));
    assert_eq!((r["outcome"].as_str(), r["fact"]["valid_from"].as_str()), (Some("recorded"), Some("2024-01-10")));
    assert_eq!(ok(&mut tools, "fact", json!({}))["catalogue"][0]["attribute"], "lives_in");
}

#[test]
fn facts_update_dispute_and_keep_their_history() {
    let t = Temp::new("facts");
    let mut tools = tools(&t);
    let base = json!({ "subject": "Asha", "attribute": "lives_in", "cardinality": "one", "trust": "user" });
    let with = |extra: Value| {
        let mut v = base.clone();
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    };
    ok(&mut tools, "store", with(json!({ "value": "Kochi", "valid_from": "2024-01-10", "source": "chat 1" })));
    ok(&mut tools, "store", with(json!({ "value": "Pune", "valid_from": "2025-06-01", "source": "chat 2" })));
    let again = ok(&mut tools, "store", with(json!({ "value": "pune", "valid_from": "2025-09-01" })));
    assert!(again["outcome"].as_str().unwrap().starts_with("already known"));
    let web = ok(&mut tools, "store", with(json!({ "value": "Paris", "valid_from": "2026-01-01", "trust": "web", "source": "a blog" })));
    assert!(web["outcome"].as_str().unwrap().starts_with("held"));

    let now = ok(&mut tools, "fact", json!({ "subject": "Asha", "attribute": "lives_in" }));
    assert_eq!((now["status"].as_str(), now["values"][0].as_str()), (Some("conflicting"), Some("Pune")));
    assert_eq!(now["facts"][0]["source"], "chat 2");
    assert_eq!(now["disputed_by"][0]["value"], "Paris");

    let then = ok(&mut tools, "timeline", json!({ "subject": "Asha", "attribute": "lives_in", "at": "2024-08-01" }));
    assert_eq!(then["values"][0], "Kochi");
    let all = ok(&mut tools, "timeline", json!({ "subject": "Asha", "attribute": "lives_in" }));
    assert_eq!(all["history"].as_array().unwrap().len(), 3);
    assert_eq!(all["history"][0]["valid_to"], "2025-06-01");
    let early = ok(&mut tools, "timeline", json!({ "subject": "Asha", "attribute": "lives_in", "as_of_write": 1 }));
    assert_eq!(early["values"][0], "Kochi");

    ok(&mut tools, "store", json!({ "subject": "Meena Iyer", "attribute": "lives_in", "value": "Chennai", "trust": "user" }));
    let short = ok(&mut tools, "fact", json!({ "subject": "Meena", "attribute": "lives_in" }));
    assert_eq!((short["values"][0].as_str(), short["answered_for_subject"].as_str()), (Some("Chennai"), Some("meena iyer")));
    let unknown = ok(&mut tools, "fact", json!({ "subject": "Ravi", "attribute": "lives_in" }));
    assert_eq!(unknown["status"], "not_recorded");
    let no_attr = ok(&mut tools, "fact", json!({ "subject": "Asha", "attribute": "shoe_size" }));
    assert_eq!(no_attr["status"], "not_recorded");
}

#[test]
fn documents_are_stored_found_read_and_forgotten() {
    let t = Temp::new("docs");
    let mut tools = tools(&t);
    let v1 = "Office hours are 9 to 5.\n\nThe door code is 4471.\n\nLaptops must be encrypted.";
    let r = ok(&mut tools, "store", json!({ "name": "handbook", "text": v1, "source": "hr.pdf", "trust": "document" }));
    assert_eq!((r["version"].as_i64(), r["new_passages"].as_i64()), (Some(1), Some(3)));
    let r = ok(&mut tools, "store", json!({ "name": "handbook", "text": v1.replace("9 to 5", "10 to 6") }));
    assert_eq!((r["version"].as_i64(), r["new_passages"].as_i64()), (Some(2), Some(1)));

    let s = ok(&mut tools, "search", json!({ "query": "what are the office hours" }));
    assert_eq!((s["status"].as_str(), s["matched_by"].as_str()), (Some("found"), Some("keywords")));
    assert!(s["results"][0]["text"].as_str().unwrap().contains("10 to 6"));
    let s = ok(&mut tools, "search", json!({ "query": "laptop encryption" }));
    assert_eq!(s["matched_by"], "keywords and meaning");
    assert!(s["results"][0]["text"].as_str().unwrap().contains("encrypted"));
    assert_eq!(ok(&mut tools, "grep", json!({ "text": "4471" }))["results"][0]["item"], "handbook");
    assert_eq!(ok(&mut tools, "grep", json!({ "text": "9 to 5" }))["status"], "not_recorded");

    let old = ok(&mut tools, "read", json!({ "name": "handbook", "version": 1 }));
    assert!(old["text"].as_str().unwrap().contains("9 to 5"));
    assert_eq!((old["source"].as_str(), old["latest_version"].as_i64()), (Some("hr.pdf"), Some(2)));
    let short = ok(&mut tools, "read", json!({ "name": "handbook", "max_tokens": 5 }));
    assert_eq!((short["text"].as_str().unwrap().len(), short["truncated"].as_bool()), (20, Some(true)));
    let missing = ok(&mut tools, "read", json!({ "name": "nope" }));
    assert_eq!((missing["status"].as_str(), missing["known_documents"][0].as_str()), (Some("not_recorded"), Some("handbook")));

    assert_eq!(ok(&mut tools, "forget", json!({ "name": "handbook" }))["passages_removed"], 4);
    assert_eq!(ok(&mut tools, "search", json!({ "query": "office hours" }))["status"], "not_recorded");
    assert_eq!(ok(&mut tools, "search", json!({ "query": "laptop encryption", "mode": "semantic" }))["status"], "not_recorded");
    assert!(tools.call("forget", &json!({})).is_err());
}

#[test]
fn the_server_answers_json_rpc_over_standard_input_and_output() {
    let t = Temp::new("server");
    let mut child = Command::new(env!("CARGO_BIN_EXE_keptdb-mcp"))
        .arg(&t.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    fn ask(stdin: &mut impl Write, lines: &mut impl Iterator<Item = std::io::Result<String>>, request: Value) -> Value {
        writeln!(stdin, "{request}").unwrap();
        serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap()
    }
    macro_rules! ask {
        ($request:expr) => {
            ask(&mut stdin, &mut lines, $request)
        };
    }

    let init = ask!(json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "protocolVersion": "2025-06-18" } }));
    assert_eq!(init["result"]["serverInfo"]["name"], "keptdb");
    writeln!(stdin, "{}", json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })).unwrap(); // no reply expected
    assert_eq!(ask!(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }))["result"]["tools"].as_array().unwrap().len(), 10);

    let call = |name: &str, arguments: Value| json!({ "jsonrpc": "2.0", "id": 9, "method": "tools/call", "params": { "name": name, "arguments": arguments } });
    let stored = ask!(call("store", json!({ "name": "note", "text": "The server room code is 4471." })));
    assert_eq!(stored["result"]["isError"], false);
    let found = ask!(call("grep", json!({ "text": "4471" })));
    let body: Value = serde_json::from_str(found["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
    assert_eq!(body["results"][0]["item"], "note");

    let bad = ask!(call("store", json!({ "subject": "Asha", "attribute": "lives_in", "value": "Kochi" })));
    assert_eq!(bad["result"]["isError"], true, "a tool failure is a result the agent can read, not a protocol error");
    assert_eq!(ask!(json!({ "jsonrpc": "2.0", "id": 3, "method": "resources/list" }))["error"]["code"], -32601);
    writeln!(stdin, "not json").unwrap();
    let garbled: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
    assert_eq!(garbled["error"]["code"], -32700);

    drop(stdin);
    assert!(child.wait().unwrap().success(), "the server exits cleanly when its input closes");
}

#[test]
fn a_dispute_is_listed_and_settled() {
    let t = Temp::new("resolve");
    let mut tools = tools(&t);
    let base = json!({ "subject": "Asha", "attribute": "lives_in", "cardinality": "one" });
    let with = |extra: Value| {
        let mut v = base.clone();
        v.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        v
    };
    ok(&mut tools, "store", with(json!({ "value": "Pune", "valid_from": "2025-06-01", "trust": "user" })));
    ok(&mut tools, "store", with(json!({ "value": "Paris", "valid_from": "2026-01-01", "trust": "web", "source": "a blog" })));
    let open = ok(&mut tools, "resolve", json!({}));
    assert_eq!(open["open_disputes"].as_array().unwrap().len(), 1);
    assert_eq!((open["open_disputes"][0]["believed"]["value"].as_str(), open["open_disputes"][0]["held"]["value"].as_str()), (Some("Pune"), Some("Paris")));
    assert!(tools.call("resolve", &json!({ "held_id": open["open_disputes"][0]["held_id"] })).is_err(), "accept must be stated");

    let settled = ok(&mut tools, "resolve", json!({ "held_id": open["open_disputes"][0]["held_id"], "accept": true }));
    assert_eq!((settled["status"].as_str(), settled["values"][0].as_str()), (Some("found"), Some("Paris")));
    assert!(ok(&mut tools, "resolve", json!({}))["open_disputes"].as_array().unwrap().is_empty());
}

#[test]
fn a_write_is_found_in_the_log_and_undone() {
    let t = Temp::new("undo");
    let mut tools = tools(&t);
    ok(&mut tools, "store", json!({ "subject": "Asha", "attribute": "lives_in", "value": "Kochi", "cardinality": "one", "valid_from": "2024-01-10", "trust": "user" }));
    ok(&mut tools, "store", json!({ "subject": "Asha", "attribute": "lives_in", "value": "Pune", "valid_from": "2025-06-01", "trust": "user" }));
    let log = ok(&mut tools, "undo", json!({}));
    let last = &log["recent_writes"][0];
    assert_eq!(last["kind"], "put");
    ok(&mut tools, "undo", json!({ "write": last["write"] }));
    assert_eq!(ok(&mut tools, "fact", json!({ "subject": "Asha", "attribute": "lives_in" }))["values"][0], "Kochi");
    assert_eq!(ok(&mut tools, "undo", json!({}))["recent_writes"][1]["undone"], true);
    assert!(tools.call("undo", &json!({ "write": 999 })).is_err());
}

#[test]
fn a_note_is_marked_when_a_file_it_names_changes() {
    let t = Temp::new("links");
    let mut tools = tools(&t);
    let project = t.0.with_extension("project");
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::write(project.join("src/export.ts"), "limit = 50000").unwrap();
    std::fs::write(project.join("src/queue.ts"), "postgres").unwrap();
    tools.engine.files_root = project.clone();

    let stored = ok(&mut tools, "store", json!({ "name": "notes/export", "text": "The export in src/export.ts times out above 50,000 rows." }));
    assert_eq!(stored["linked_files"], json!(["src/export.ts"]));
    let stored = ok(&mut tools, "store", json!({ "name": "notes/queue", "text": "We dropped Redis for the job queue.", "files": ["src/queue.ts"] }));
    assert_eq!(stored["linked_files"], json!(["src/queue.ts"]));
    let found = ok(&mut tools, "search", json!({ "query": "export times out" }));
    assert!(found["results"][0].get("may_be_out_of_date").is_none());

    std::fs::write(project.join("src/export.ts"), "limit = 100000").unwrap();
    std::fs::remove_file(project.join("src/queue.ts")).unwrap();
    let found = ok(&mut tools, "search", json!({ "query": "export times out" }));
    assert_eq!(found["results"][0]["may_be_out_of_date"], json!(["src/export.ts changed"]));
    assert_eq!(ok(&mut tools, "grep", json!({ "text": "Redis" }))["results"][0]["may_be_out_of_date"], json!(["src/queue.ts no longer exists"]));
    assert_eq!(ok(&mut tools, "read", json!({ "name": "notes/queue" }))["may_be_out_of_date"], json!(["src/queue.ts no longer exists"]));

    // A path outside the project stores nothing.
    assert!(tools.call("store", &json!({ "name": "notes/bad", "text": "x", "files": ["../secret"] })).is_err());
    assert_eq!(ok(&mut tools, "read", json!({ "name": "notes/bad" }))["status"], "not_recorded");
    let _ = std::fs::remove_dir_all(&project);
}

#[test]
fn a_fact_read_from_a_file_follows_the_file() {
    let t = Temp::new("probes");
    let mut tools = tools(&t);
    let project = t.0.with_extension("project");
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::fs::write(project.join("src/config.ts"), "export const PORT = 8080;\n").unwrap();
    tools.engine.files_root = project.clone();

    let stored = ok(&mut tools, "store", json!({ "subject": "orion", "attribute": "api_port", "value": "8080", "cardinality": "one", "definition": "the port the API listens on", "read_from": "src/config.ts" }));
    assert_eq!(stored["read_from"]["file"], "src/config.ts");
    assert_eq!(ok(&mut tools, "fact", json!({ "subject": "orion", "attribute": "api_port" }))["values"], json!(["8080"]));

    // The file changes; every tool answers with the new value, and the old one is history.
    std::fs::write(project.join("src/config.ts"), "export const PORT = 9090;\n").unwrap();
    let fact = ok(&mut tools, "fact", json!({ "subject": "orion", "attribute": "api_port" }));
    assert_eq!((&fact["values"], &fact["read_from"], &fact["could_not_check"]), (&json!(["9090"]), &json!("src/config.ts"), &Value::Null));
    assert_eq!(fact["facts"][0]["source"], "read from src/config.ts");
    assert!(ok(&mut tools, "ask", json!({ "question": "What is orion's api port?" }))["answer"].as_str().unwrap().contains("9090"));
    let timeline = ok(&mut tools, "timeline", json!({ "subject": "orion", "attribute": "api_port" })).to_string();
    assert!(timeline.contains("8080") && timeline.contains("9090"), "{timeline}");

    // The constant is renamed: the value is kept, with a warning.
    std::fs::write(project.join("src/config.ts"), "export const API_PORT = 7000;\n").unwrap();
    let fact = ok(&mut tools, "fact", json!({ "subject": "orion", "attribute": "api_port" }));
    assert_eq!((&fact["values"], &fact["could_not_check"]), (&json!(["9090"]), &json!("src/config.ts no longer says it the way it did")));

    // A value that is not in the file is refused, and an explicit pattern is accepted.
    assert!(tools.call("store", &json!({ "subject": "orion", "attribute": "host", "value": "example.org", "cardinality": "one", "definition": "host", "read_from": "src/config.ts" })).is_err());
    let stored = ok(&mut tools, "store", json!({ "subject": "orion", "attribute": "api_port", "value": "7000", "read_from": { "file": "src/config.ts", "pattern": "API_PORT = (\\d+)" } }));
    assert_eq!(stored["read_from"]["pattern"], "API_PORT = (\\d+)");
    assert_eq!(tools.call_from_code("probes", &json!({})).unwrap()[0]["could_not_check"], Value::Null);
    let _ = std::fs::remove_dir_all(&project);
}

#[test]
fn an_answer_comes_with_other_questions_to_ask() {
    let t = Temp::new("suggest");
    let mut tools = tools(&t);
    for (attribute, value) in [("diet", "vegan"), ("city", "Pune")] {
        ok(&mut tools, "store", json!({ "subject": "Maya", "attribute": attribute, "value": value, "cardinality": "one", "definition": attribute }));
    }
    assert_eq!(ok(&mut tools, "ask", json!({ "question": "What is Maya's diet?" }))["also_ask"], json!(["What is Maya's city?"]));
    assert_eq!(tools.call_from_code("suggest", &json!({ "about": "maya c" })).unwrap(), json!(["What is Maya's city?"]));
    assert_eq!(ok(&mut tools, "ask", json!({ "question": "Where is the moon?" }))["also_ask"], json!([]));
}

#[test]
fn ask_is_a_tool_for_agents() {
    let t = Temp::new("ask");
    let mut tools = tools(&t);
    for (value, since) in [("Kochi", "2024-01-10"), ("Pune", "2025-06-01")] {
        ok(&mut tools, "store", json!({ "subject": "Asha", "attribute": "lives_in", "value": value, "cardinality": "one",
            "definition": "the city a person lives in", "valid_from": since, "trust": "user", "source": "chat" }));
    }
    let now = ok(&mut tools, "ask", json!({ "question": "Where does Asha live?" }));
    assert_eq!((now["status"].as_str(), now["via"].as_str()), (Some("found"), Some("description")));
    assert_eq!(now["answer"], "Asha's lives in is Pune, since 2025-06-01 (chat).");
    let then = ok(&mut tools, "ask", json!({ "question": "Was Asha in Kochi in August 2024?" }));
    assert_eq!((then["yes"].as_bool(), then["values"][0].as_str()), (Some(true), Some("Kochi")));
    assert_eq!(ok(&mut tools, "ask", json!({ "question": "Who is Asha's employer?" }))["status"], "unclear");
    assert!(tools.call("ask", &json!({})).is_err());
}

#[test]
fn stored_documents_are_read_for_facts_in_the_background() {
    let t = Temp::new("reader");
    let engine = Engine::open(&t.0, Box::new(HashEmbedder::default())).unwrap();
    Catalogue::defaults().install(&engine.store).unwrap();
    let (wake, reader) = spawn_reader(t.0.clone(), || {
        let model = Scripted::new()
            .sentence("Asha lives in Kochi.", &[(0.9, "Asha", "lives_in", "Kochi")], &[("Asha", "person")])
            .sentence("Asha lives in Pune.", &[(0.9, "Asha", "lives_in", "Pune")], &[("Asha", "person")]);
        Ok(Box::new(model) as Box<dyn Model>)
    });
    let mut tools = Tools::new(engine).with_reader(wake);

    let r = ok(&mut tools, "store", json!({ "name": "people", "text": "Asha lives in Kochi.", "trust": "document", "source": "hr.pdf" }));
    assert!(r["facts"].as_str().unwrap().contains("background"));
    ok(&mut tools, "store", json!({ "name": "people", "text": "Asha lives in Pune.", "trust": "document", "source": "hr.pdf" }));

    // Tool calls are answered while the reader works; wait for it to catch up.
    let mut waiting = 1;
    for _ in 0..200 {
        waiting = ok(&mut tools, "fact", json!({}))["documents_waiting_to_be_read_for_facts"].as_i64().unwrap();
        if waiting == 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(waiting, 0);
    let now = ok(&mut tools, "fact", json!({ "subject": "Asha", "attribute": "lives_in" }));
    assert_eq!((now["values"][0].as_str(), now["facts"][0]["source"].as_str(), now["facts"][0]["trust"].as_str()), (Some("Pune"), Some("people@v2"), Some("document")));
    let all = ok(&mut tools, "timeline", json!({ "subject": "Asha", "attribute": "lives_in" }));
    assert_eq!(all["history"].as_array().unwrap().len(), 2);

    drop(tools);
    reader.join().unwrap();
}

#[cfg(feature = "pdf")]
#[test]
fn store_reads_a_pdf_and_search_gives_the_page() {
    let t = Temp::new("pdf");
    let mut tools = tools(&t);
    let handbook = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/data/handbook.pdf");
    let stored = ok(&mut tools, "store", json!({ "file": handbook, "source": "HR" }));
    assert_eq!((&stored["name"], &stored["pages"], &stored["passages"], &stored["version"]), (&json!("handbook.pdf"), &json!(3), &json!(5), &json!(1)));
    assert!(stored.get("pages_without_text").is_none());

    let found = ok(&mut tools, "search", json!({ "query": "paid leave" }));
    assert_eq!((&found["status"], &found["results"][0]["item"], &found["results"][0]["page"]), (&json!("found"), &json!("handbook.pdf"), &json!(2)));
    assert_eq!(ok(&mut tools, "grep", json!({ "text": "2,000 dollars" }))["results"][0]["page"], 3);

    // A document stored as text has no page, and 'text' and 'file' do not mix.
    ok(&mut tools, "store", json!({ "name": "notes", "text": "Paid leave is booked through the staff portal." }));
    let notes = ok(&mut tools, "grep", json!({ "text": "staff portal" }));
    assert!(notes["results"][0].get("page").is_none());
    assert!(tools.call("store", &json!({ "name": "x", "text": "a", "file": handbook })).unwrap_err().contains("not both"));
    assert!(tools.call("store", &json!({ "file": "no/such/file.pdf" })).unwrap_err().contains("cannot read no/such/file.pdf"));
}
