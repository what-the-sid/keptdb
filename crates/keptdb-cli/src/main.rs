//! keptdb: a small command-line front end to the core store.

use keptdb_core::{Cardinality, Change, Durability, Fact, NewFact, Resolution, Status, Store, StoreOptions, Trust};
use std::io::Write;
use std::time::{SystemTime, UNIX_EPOCH};

const USAGE: &str = "usage: keptdb <file> <command>

  attr <name> <one|many> [definition]         add an attribute to the catalogue
  put <subject> <attribute> <value> [--at N|YYYY-MM-DD] [--trust user|document|tool|web|agent] [--source S]
  retract <subject> <attribute> <value> [--at N|YYYY-MM-DD]
  fact <subject> <attribute> [--at N|YYYY-MM-DD]         what is true now, or was true then
  believed <write-number> <subject> <attribute>
  history <subject> <attribute>
  why <fact-id>
  conflicts
  resolve <held-fact-id> <accept|keep>         settle a conflict
  alias <name> <same-as>                      two names for one subject
  log                                         every write, with its number
  undo <write-number>                         take back a put or a retraction
  ask <question...> [--model NAME] [--at N|YYYY-MM-DD]     a question in plain words; --at sets the date taken as today
  context <request...> [--model NAME]         what is stored that bears on a request, as text for a language model's prompt
  suggest [words...]                          questions the store can answer, narrowed by what has been typed
  brief [--budget N]                          what a new session should know, in N characters (default 1600)
  recall [words...] [--model NAME]            what is stored about a message; prints nothing unless confident
  hooks [--model NAME]                        settings that make Claude Code run brief and recall by itself
  teach <attribute> <words...>                teach ask a wording: teach manager boss
  wordings                                    every taught wording
  unteach <words...>
  search <words...>
  find <words...> [--model NAME]              the stored passages that best match, with the document and page
  check                                       verify the file, the log and stored content

  store <name> <file> [--trust T] [--source S] [--note N] [--files a,b]
                                              store a document from a text file or a PDF (use - for
                                              standard input). File paths in its text, and those in
                                              --files, are linked to it
  probe <subject> <attribute> <file> [pattern]
                                              read this fact from a file from now on. The pattern's first
                                              group captures the value; without one it is worked out from
                                              the recorded value
  probes                                      facts read from files, and any that could not be checked
  unprobe <subject> <attribute>
  stale                                       notes whose linked files changed or are gone
  confirm <name>                              the note still holds: record its files as they are now
  read <name> [--version N | --snapshot LABEL]
  versions <name>
  diff <name> <from> <to>
  rollback <name> <version>
  snapshot <label>                            name the current state
  snapshots

Linked file paths are relative to the folder you run in, or to --root DIR.
Times are whole numbers; the default is now, in milliseconds since 1970.
Add --fast to trade power-loss safety for speed (see README).";

fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Remove `--name value` from the arguments and return the value.
fn flag(args: &mut Vec<String>, name: &str) -> Option<String> {
    let i = args.iter().position(|a| a == name)?;
    if i + 1 >= args.len() {
        return None;
    }
    args.remove(i);
    Some(args.remove(i))
}

fn show(f: &Fact) -> String {
    format!(
        "#{} {} / {} = {}  [valid {}{}; trust {}{}]",
        f.id,
        f.subject,
        f.attribute,
        f.value,
        keptdb_core::show_time(f.valid_from),
        f.valid_to.map(|t| format!(" to {}", keptdb_core::show_time(t))).unwrap_or_else(|| " onward".into()),
        f.trust.as_str(),
        if f.held { "; held" } else { "" }
    )
}

/// The output of `brief` or `recall`, or `None` when there is nothing to say.
fn delivered(args: &[String], model: Option<&str>, budget: Option<usize>, now: i64, root: &std::path::Path) -> Result<Option<String>, Box<dyn std::error::Error>> {
    let mut engine = match model {
        None => keptdb_search::Engine::open_keyword_only(&args[0]).map_err(|e| e.to_string())?,
        #[cfg(feature = "model2vec")]
        Some(name) => keptdb_search::Engine::open(&args[0], Box::new(keptdb_search::Model2Vec::load(name)?)).map_err(|e| e.to_string())?,
        #[cfg(not(feature = "model2vec"))]
        Some(_) => keptdb_search::Engine::open_keyword_only(&args[0]).map_err(|e| e.to_string())?,
    };
    engine.files_root = root.to_path_buf();
    let _ = engine.recheck(now); // facts read from files are brought up to date first
    if args[1] == "context" {
        let text = engine.context(&args[2..].join(" "), budget.unwrap_or(keptdb_search::BRIEF_CHARS), now).map_err(|e| e.to_string())?;
        return Ok(Some(text).filter(|t| !t.is_empty()));
    }
    if args[1] == "find" {
        use keptdb_search::SearchStatus::*;
        let found = engine.search(&args[2..].join(" "), &keptdb_search::SearchOptions::default()).map_err(|e| e.to_string())?;
        let mut out = String::from(match found.status {
            Found => "",
            WeakMatch => "no close match; these only share some of the words:\n",
            NotRecorded => "nothing stored matches\n",
        });
        for hit in &found.hits {
            let page = engine.store.page_of(&hit.item, hit.position)?.map(|p| format!(", page {p}")).unwrap_or_default();
            out.push_str(&format!("{}{page}: {}\n", hit.item, hit.text));
        }
        return Ok(Some(out));
    }
    if args[1] == "brief" {
        let brief = engine.brief(budget.unwrap_or(keptdb_search::BRIEF_CHARS)).map_err(|e| e.to_string())?;
        return Ok(Some(brief).filter(|b| !b.is_empty()));
    }
    // The message: the words given, or standard input. A hook passes JSON
    // with the user's text under "prompt"; anything else is taken as the text.
    let message = if args.len() > 2 {
        args[2..].join(" ")
    } else {
        let mut input = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut input)?;
        match serde_json::from_str::<serde_json::Value>(&input) {
            Ok(serde_json::Value::Object(fields)) => fields.get("prompt").and_then(|p| p.as_str()).unwrap_or_default().to_string(),
            _ => input,
        }
    };
    Ok(engine.recall(&message, now).map_err(|e| e.to_string())?)
}

/// Settings for Claude Code: run `brief` when a session starts and `recall` on each message.
fn hook_settings(file: &str, model: Option<&str>) -> String {
    let model = model.map(|m| format!(" --model {m}")).unwrap_or_default();
    let hook = |command: String| serde_json::json!([{ "hooks": [{ "type": "command", "command": command, "timeout": 10 }] }]);
    let settings = serde_json::json!({ "hooks": {
        "SessionStart": hook(format!("keptdb {file} brief")),
        "UserPromptSubmit": hook(format!("keptdb {file} recall{model}")),
    } });
    serde_json::to_string_pretty(&settings).unwrap()
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        return Err(USAGE.into());
    }
    let at = flag(&mut args, "--at")
        .map(|v| keptdb_core::parse_time(&v).ok_or(format!("--at takes a whole number or a date like 2026-03-14, not '{v}'")))
        .transpose()?;
    let trust = flag(&mut args, "--trust").map(|v| Trust::parse(&v)).transpose()?.unwrap_or(Trust::User);
    let source = flag(&mut args, "--source").unwrap_or_default();
    let note = flag(&mut args, "--note").unwrap_or_default();
    let version = flag(&mut args, "--version").map(|v| v.parse::<i64>()).transpose()?;
    let snapshot = flag(&mut args, "--snapshot");
    let model = flag(&mut args, "--model");
    let fast = match args.iter().position(|a| a == "--fast") {
        Some(i) => {
            args.remove(i);
            true
        }
        None => false,
    };
    if args.len() < 2 {
        return Err(USAGE.into());
    }
    let files = flag(&mut args, "--files").unwrap_or_default();
    let root = flag(&mut args, "--root").map(std::path::PathBuf::from).unwrap_or(std::env::current_dir()?);
    let budget = flag(&mut args, "--budget").map(|v| v.parse::<usize>()).transpose()?;
    if args.len() < 2 {
        return Err(USAGE.into());
    }
    // The hook commands run on every session and every message. They must
    // never create a file, and never get in the way: with no memory, or on
    // any error, they print nothing and succeed.
    match args[1].as_str() {
        "hooks" => {
            println!("{}", hook_settings(&args[0], model.as_deref()));
            return Ok(());
        }
        "find" if args.len() < 3 => return Err("find needs the words to look for".into()),
        "brief" | "recall" | "context" | "find" => {
            if std::path::Path::new(&args[0]).exists() {
                if let Ok(Some(text)) = delivered(&args, model.as_deref(), budget, at.unwrap_or_else(now), &root) {
                    print!("{text}");
                }
            }
            return Ok(());
        }
        _ => {}
    }
    let mut store = Store::open_with(&args[0], if fast { Durability::Fast } else { Durability::Full })?;
    let rest: Vec<&str> = args[2..].iter().map(String::as_str).collect();
    // Before a question is answered, facts read from files are re-read.
    if matches!(args[1].as_str(), "fact" | "ask" | "history" | "probes") && at.is_none() {
        for checked in store.check_probes(&root, now())? {
            if let keptdb_core::Checked::Changed { from, to, .. } = checked.outcome {
                eprintln!("{} {}: {} now says {to} (was {})", checked.subject, checked.attribute, checked.path, from.unwrap_or_else(|| "not recorded".into()));
            }
        }
        for probe in store.probes()? {
            if let (Some(problem), true) = (probe.problem(), args[1] != "probes") {
                eprintln!("could not re-check {} {}: {problem}", probe.subject, probe.attribute);
            }
        }
    }

    match (args[1].as_str(), rest.as_slice()) {
        ("attr", [name, card, definition @ ..]) => {
            let card = match *card {
                "one" => Cardinality::One,
                "many" => Cardinality::Many,
                _ => return Err("cardinality must be 'one' or 'many'".into()),
            };
            store.define_attribute(name, card, &definition.join(" "))?;
            println!("attribute {name} defined");
        }
        ("put", [subject, attribute, value]) => {
            let f = store.put_with(NewFact {
                subject,
                attribute,
                value,
                valid_from: at.unwrap_or_else(now),
                trust,
                source: &source,
            })?;
            println!("{}\n  rule: {}", show(&f), f.rule);
        }
        ("retract", [subject, attribute, value]) => {
            println!("ended {} fact(s)", store.retract(subject, attribute, value, at.unwrap_or_else(now))?);
        }
        ("ask", question) if !question.is_empty() => {
            let engine = match &model {
                None => keptdb_search::Engine::open_keyword_only(&args[0]).map_err(|e| e.to_string())?,
                #[cfg(feature = "model2vec")]
                Some(name) => keptdb_search::Engine::open(&args[0], Box::new(keptdb_search::Model2Vec::load(name)?)).map_err(|e| e.to_string())?,
                #[cfg(not(feature = "model2vec"))]
                Some(_) => return Err("this build has no embedding model; install with --features model2vec to use --model".into()),
            };
            let asked = engine.ask(&question.join(" "), at.unwrap_or_else(now)).map_err(|e| e.to_string())?;
            println!("{}", asked.answer);
        }
        ("probe", [subject, attribute, file, pattern @ ..]) if pattern.len() <= 1 => {
            let probe = store.attach_probe(subject, attribute, file, pattern.first().copied(), &root, now())?;
            println!("{subject} {attribute} is now read from {} with the pattern: {}", probe.path, probe.pattern);
        }
        ("probes", []) => {
            for probe in store.probes()? {
                let problem = probe.problem().map(|p| format!("  [could not check: {p}]")).unwrap_or_default();
                println!("{} {}: {}  {}{problem}", probe.subject, probe.attribute, probe.path, probe.pattern);
            }
        }
        ("unprobe", [subject, attribute]) => println!("{}", if store.detach_probe(subject, attribute)? { "removed" } else { "that fact is not read from a file" }),
        ("stale", []) => {
            let stale = store.stale_items(&root)?;
            for (item, because) in &stale {
                println!("{item}: {}", because.iter().map(|s| s.describe()).collect::<Vec<_>>().join(", "));
            }
            if stale.is_empty() {
                println!("no note has a linked file that changed");
            }
        }
        ("confirm", [name]) => println!("{name}: confirmed against {} linked files", store.confirm_files(name, &root)?),
        ("teach", [attribute, wording @ ..]) if !wording.is_empty() => {
            let engine = keptdb_search::Engine::open_keyword_only(&args[0]).map_err(|e| e.to_string())?;
            let phrase = engine.teach(&wording.join(" "), attribute, &source, now()).map_err(|e| e.to_string())?;
            println!("learned: '{phrase}' means {attribute}");
        }
        ("suggest", typed) => {
            let engine = keptdb_search::Engine::open_keyword_only(&args[0]).map_err(|e| e.to_string())?;
            for question in engine.suggest(&typed.join(" "), keptdb_search::SUGGESTIONS, None, at.unwrap_or_else(now)).map_err(|e| e.to_string())? {
                println!("{question}");
            }
        }
        ("wordings", []) => store.wordings()?.iter().for_each(|(phrase, attribute, _)| println!("'{phrase}' means {attribute}")),
        ("unteach", wording) if !wording.is_empty() => {
            println!("{}", if store.forget_wording(&wording.join(" "))? { "forgotten" } else { "not a taught wording" });
        }
        ("fact", [subject, attribute]) => {
            let a = match at {
                Some(t) => store.fact_at(subject, attribute, t)?,
                None => store.fact(subject, attribute)?,
            };
            print_answer(&a);
        }
        ("believed", [seq, subject, attribute]) => print_answer(&store.believed_at(seq.parse()?, subject, attribute)?),
        ("history", [subject, attribute]) => store.history(subject, attribute)?.iter().for_each(|f| println!("{}", show(f))),
        ("why", [id]) => store.why(id.parse()?)?.iter().for_each(|l| println!("{l}")),
        ("conflicts", []) => {
            for c in store.conflicts()? {
                println!("current: {}\n   held: {}", show(&store.get(c.current)?), show(&store.get(c.held)?));
            }
        }
        ("resolve", [id, how]) => {
            let how = match *how {
                "accept" => Resolution::AcceptHeld,
                "keep" => Resolution::KeepCurrent,
                _ => return Err("say 'accept' or 'keep'".into()),
            };
            print_answer(&store.resolve_conflict(id.parse()?, how)?);
        }
        ("alias", [name, same_as]) => {
            store.alias(name, same_as)?;
            println!("{name} is now the same subject as {same_as}");
        }
        ("log", []) => {
            for e in store.log()? {
                println!("{:>5}  {:<8} {}{}", e.seq, e.kind, e.summary, if e.undone { "  (undone)" } else { "" });
            }
        }
        ("undo", [seq]) => {
            store.undo(seq.parse()?)?;
            println!("write {seq} undone");
        }
        // Test support: time N writes.
        ("bench", [n]) => {
            let n: i64 = n.parse()?;
            store.define_attribute("lives_in", Cardinality::One, "")?;
            let start = std::time::Instant::now();
            for i in 0..n {
                store.put(&format!("person {}", i % 50), "lives_in", &format!("city {i}"), i)?;
            }
            let secs = start.elapsed().as_secs_f64();
            println!("{n} writes in {secs:.2} s: {:.0} writes/s, {:.2} ms each", n as f64 / secs, 1000.0 * secs / n as f64);
        }
        ("search", words) if !words.is_empty() => store.search(&words.join(" "))?.iter().for_each(|f| println!("{}", show(f))),
        ("check", []) => {
            let sound = store.check()?;
            let before = store.all_facts()?;
            store.rebuild()?;
            let matches = before == store.all_facts()?;
            let content = store.verify_content()?;
            println!(
                "file sound: {sound}\nfacts match the log: {matches}\nstored content intact: {content}\nwrites: {}",
                store.last_seq()?
            );
            if !(sound && matches && content) {
                std::process::exit(2);
            }
        }
        ("store", [name, file]) => {
            let read = if *file == "-" {
                keptdb_search::FileText { text: std::io::read_to_string(std::io::stdin())?, pages: None, pages_without_text: vec![] }
            } else {
                let size = std::fs::metadata(file).map_err(|e| format!("cannot read {file}: {e}"))?.len();
                if size > keptdb_search::MAX_FILE_BYTES {
                    return Err(format!("{file} is {} MB; files over {} MB are not read", size >> 20, keptdb_search::MAX_FILE_BYTES >> 20).into());
                }
                keptdb_search::file_text(&std::fs::read(file)?).map_err(|e| format!("{file}: {e}"))?
            };
            let text = read.text;
            let mut named: Vec<&str> = files.split(',').map(str::trim).filter(|f| !f.is_empty()).collect();
            // A file inside the project folder is linked to its stored text, so that
            // the text is flagged when the file changes.
            let inside = std::path::Path::new(file).canonicalize().ok().zip(root.canonicalize().ok()).and_then(|(f, r)| Some(f.strip_prefix(r).ok()?.to_string_lossy().into_owned()));
            named.extend(inside.as_deref());
            store.check_files(&root, &named)?;
            let r = store.store_item_with(name, &text, StoreOptions { trust, source: &source, note: &note })?;
            let linked = store.link_files(name, &root, &named, &text)?;
            if r.changed {
                println!("{name}: version {} ({} passages, {} new)", r.version.number, r.version.passages, r.new_passages);
            } else {
                println!("{name}: unchanged, still version {}", r.version.number);
            }
            if let Some(pages) = read.pages {
                match read.pages_without_text.len() {
                    0 => println!("read {pages} pages"),
                    n => println!("read {pages} pages; {n} had no text (scanned or blank): {}", read.pages_without_text.iter().map(|p| p.to_string()).collect::<Vec<_>>().join(", ")),
                }
            }
            if !linked.is_empty() {
                println!("linked to: {}", linked.join(", "));
            }
        }
        ("read", [name]) => {
            let text = match (version, &snapshot) {
                (Some(n), _) => Some(store.read_version(name, n)?),
                (None, Some(label)) => store.read_item_at(name, store.snapshot_seq(label)?)?,
                (None, None) => store.read_item(name)?,
            };
            match text {
                Some(t) => print!("{t}"),
                None => return Err(format!("no item named '{name}'").into()),
            }
        }
        ("versions", [name]) => {
            for v in store.item_history(name)? {
                println!(
                    "version {}  write {}  trust {}  {} passages  {} {}",
                    v.number, v.recorded_at, v.trust.as_str(), v.passages, v.source, v.note
                );
            }
        }
        ("diff", [name, from, to]) => {
            for change in store.diff(name, from.parse()?, to.parse()?)? {
                let (mark, text) = match &change {
                    Change::Same(t) => (' ', t),
                    Change::Removed(t) => ('-', t),
                    Change::Added(t) => ('+', t),
                };
                text.lines().for_each(|l| println!("{mark} {l}"));
            }
        }
        ("rollback", [name, to]) => {
            let v = store.rollback_item(name, to.parse()?)?;
            println!("{name}: version {} now holds the content of version {to}", v.number);
        }
        ("snapshot", [label]) => println!("snapshot '{label}' at write {}", store.snapshot(label)?),
        ("snapshots", []) => store.snapshots()?.iter().for_each(|(n, seq)| println!("{n}  (write {seq})")),
        // Test support: write forever, printing each write number once it is
        // committed. The recovery test kills this process at a random moment.
        ("stress", []) => {
            store.define_attribute("lives_in", Cardinality::One, "")?;
            store.define_attribute("tag", Cardinality::Many, "")?;
            let out = std::io::stdout();
            let mut i = store.last_seq()?;
            loop {
                i += 1;
                let subject = format!("person {}", i % 7);
                let value = format!("value {}", i % 11);
                let attribute = if i % 3 == 0 { "tag" } else { "lives_in" };
                if i % 5 == 0 {
                    let text = format!("Shared heading\n\nBody {}\n\nFooter {}", i % 13, i % 4);
                    store.store_item(&format!("doc {}", i % 3), &text)?;
                } else {
                    store.put(&subject, attribute, &value, (i * 37) % 101)?;
                }
                let mut o = out.lock();
                writeln!(o, "{}", store.last_seq()?)?;
                o.flush()?;
            }
        }
        _ => return Err(USAGE.into()),
    }
    Ok(())
}

fn print_answer(a: &keptdb_core::Answer) {
    let status = match a.status {
        Status::Found => "found",
        Status::NotRecorded => "not recorded",
        Status::Conflicting => "conflicting",
    };
    println!("status: {status}");
    a.facts.iter().for_each(|f| println!("{}", show(f)));
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
