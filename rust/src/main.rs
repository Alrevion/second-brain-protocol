//! sb — Second Brain reference runtime (Rust).
//!
//! Commands: init · capture · promote · accept · index · search · show ·
//! neighbors · hit · run · registry · audit · check · doctor · serve ·
//! mcp-config · distill · install · hook · gen-docs.
//!
//! Tier A allowlist: memory/ only (+ --include). Plugin cards are indexed
//! separately as configuration, never as memory hits. raw/, docs/, staging/
//! are never indexed.

use sb::{audit, check, config, distill, gendocs, mcp, ops, pack, sandbox, search, store, VERSION};
use serde_json::{Map, Value};
use std::path::PathBuf;
use std::process::exit;

fn fail(message: &str) -> ! {
    eprintln!("{}", message);
    exit(1);
}

fn pairs(values: &[String]) -> Map<String, Value> {
    let mut out = Map::new();
    for item in values {
        let Some((key, value)) = item.split_once('=') else {
            fail(&format!("expected key=value, got '{}'", item));
        };
        out.insert(
            key.trim().to_string(),
            Value::String(value.trim().to_string()),
        );
    }
    out
}

struct Args {
    positional: Vec<String>,
    flags: HashMap,
}

type HashMap = std::collections::HashMap<String, Vec<String>>;

/// Flags that take no value (argparse store_true equivalents). Every other
/// `--name` consumes the next token as its value (or `--name=value` inline).
const BOOL_FLAGS: [&str; 13] = [
    "embed",
    "history",
    "local",
    "l0",
    "cards",
    "own",
    "check",
    "confirm-verified",
    "confirm-personal",
    "stage-only",
    "verified",
    "unverified",
    "verify-urls",
];

fn parse_args<I: Iterator<Item = String>>(mut it: I) -> (String, Args) {
    let cmd = it.next().unwrap_or_else(|| {
        eprintln!(
            "usage: sb <command> [args]\ncommands: init capture put promote accept index search \
                   show neighbors impact hit run registry audit check doctor serve mcp-config distill \
                   install hook gen-docs"
        );
        exit(2);
    });
    let mut args = Args {
        positional: Vec::new(),
        flags: HashMap::new(),
    };
    let mut key: Option<String> = None;
    for arg in it {
        if let Some(k) = key.take() {
            args.flags.entry(k).or_default().push(arg);
            continue;
        }
        if let Some(name) = arg.strip_prefix("--") {
            let (name, inline) = match name.split_once('=') {
                Some((n, v)) => (n.to_string(), Some(v.to_string())),
                None => (name.to_string(), None),
            };
            match inline {
                Some(v) => {
                    args.flags.entry(name).or_default().push(v);
                }
                None if BOOL_FLAGS.contains(&name.as_str()) => {
                    args.flags.entry(name).or_default();
                }
                None => {
                    key = Some(name);
                }
            }
        } else {
            args.positional.push(arg);
        }
    }
    (cmd, args)
}

impl Args {
    fn flag(&self, name: &str) -> bool {
        self.flags.contains_key(name)
    }
    fn value(&self, name: &str) -> Option<String> {
        self.flags.get(name).and_then(|v| v.first()).cloned()
    }
    fn values(&self, name: &str) -> Vec<String> {
        self.flags.get(name).cloned().unwrap_or_default()
    }
    fn pos(&self, index: usize) -> String {
        self.positional
            .get(index)
            .cloned()
            .unwrap_or_else(|| ".".into())
    }
}

fn main() {
    let mut argv = std::env::args().skip(1);
    if let Some(first) = argv.next() {
        if first == "--version" || first == "version" {
            println!("sb {}", VERSION);
            return;
        }
        run(first, argv);
    } else {
        eprintln!(
            "usage: sb <command> [args]\ncommands: init capture put promote accept index search show \
             neighbors impact hit run registry audit check doctor serve mcp-config distill install hook \
             gen-docs"
        );
        exit(2);
    }
}

fn run(cmd: String, rest: impl Iterator<Item = String>) {
    let (cmd, args) = parse_args(std::iter::once(cmd).chain(rest));
    match cmd.as_str() {
        "init" => {
            let target = PathBuf::from(&args.pos(0));
            println!("{}", ops::cmd_init(&target));
        }
        "capture" => {
            if args.positional.is_empty() {
                fail("usage: sb capture \"text\" [VAULT] [--domain D]");
            }
            let text = args.pos(0);
            let vault = PathBuf::from(args.pos(1));
            let domain = args.value("domain").unwrap_or_else(|| "inbox".into());
            match ops::cmd_capture(&vault, &text, &domain) {
                Ok(out) => println!("{}", out),
                Err(e) => fail(&e),
            }
        }
        "put" => {
            let vault = root_of(&args);
            let raw = if let Some(json_str) = args.value("json") {
                json_str
            } else if let Some(file_path) = args.value("file") {
                std::fs::read_to_string(&file_path)
                    .unwrap_or_else(|e| fail(&format!("cannot read {}: {}", file_path, e)))
            } else {
                fail("usage: sb put [VAULT] (--json '{...}' | --file atom.json) [--stage-only]");
            };
            let input: Value = serde_json::from_str(&raw)
                .unwrap_or_else(|e| fail(&format!("invalid JSON: {}", e)));
            match ops::cmd_put(
                &vault,
                &input,
                args.flag("stage-only"),
                args.flag("verify-urls"),
            ) {
                Ok(text) => println!("{}", text),
                Err(e) => fail(&e),
            }
        }
        "promote" => {
            if args.positional.len() < 2 {
                fail("usage: sb promote <seed> \"question\" [VAULT] [--domain D] [--depth L]");
            }
            let vault = PathBuf::from(args.pos(2));
            let cfg = config::load(&vault);
            match ops::cmd_promote(
                &vault,
                &args.pos(0),
                &args.pos(1),
                args.value("domain").as_deref(),
                &args
                    .value("depth")
                    .unwrap_or_else(|| cfg.default_depth_promote.clone()),
            ) {
                Ok(text) => println!("{}", text),
                Err(e) => fail(&e),
            }
        }
        "accept" => {
            if args.positional.is_empty() {
                fail("usage: sb accept <staged-ref> [VAULT] [--domain D] [--confirm-verified] [--confirm-personal] [--verify-urls]");
            }
            let vault = PathBuf::from(args.pos(1));
            match ops::cmd_accept(
                &vault,
                &args.pos(0),
                args.value("domain").as_deref(),
                args.flag("confirm-verified"),
                args.flag("confirm-personal"),
                args.flag("verify-urls"),
            ) {
                Ok(text) => println!("{}", text),
                Err(e) => fail(&e),
            }
        }
        "index" => {
            let include = args.values("include");
            store::cmd_index(&root_of(&args), args.flag("embed"), &include);
        }
        "search" => {
            if args.positional.is_empty() {
                fail("usage: sb search \"query\" [VAULT] [filters]");
            }
            let query = args.pos(0);
            let vault = PathBuf::from(args.pos(1));
            let mut filters = std::collections::HashMap::new();
            for f in ["domain", "type", "cls", "verdict", "depth"] {
                if let Some(v) = args.value(f) {
                    filters.insert(f, v);
                }
            }
            let scope = args.value("scope").unwrap_or_else(|| {
                let cfg = config::load(&vault);
                cfg.scope
            });
            let cfg = config::load(&vault);
            let opts = search::SearchOpts {
                limit: args
                    .value("limit")
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(cfg.search_limit),
                filters,
                history: args.flag("history"),
                env: pairs(&args.values("env")),
                params: pairs(&args.values("param")),
                session_local: args.flag("local"),
                l0_only: args.flag("l0"),
                include_cards: args.flag("cards"),
                verified_only: args.flag("verified"),
                unverified_only: args.flag("unverified"),
                scope,
            };
            let outcome = search::search(&vault, &query, &opts).unwrap_or_else(|e| fail(&e));
            if outcome.results.is_empty() {
                println!(
                    "{}",
                    if args.flag("l0") {
                        "no L0-eligible memory — escalate to the loop"
                    } else {
                        "nothing found"
                    }
                );
            }
            for (i, (_, atom, flags, title, _)) in outcome.results.iter().enumerate() {
                println!("{}", search::format_hit(i + 1, atom, flags, title));
            }
            if !outcome.results.is_empty() {
                let n_ver = outcome
                    .results
                    .iter()
                    .filter(|(_, atom, _, _, _)| sb::model::get_string(atom, "cls") == "verified")
                    .count();
                println!(
                    "({} verified, {} unverified)",
                    n_ver,
                    outcome.results.len() - n_ver
                );
            }
            if !outcome.cards.is_empty() {
                println!("\ndomain cards:");
                for (path, name, domains) in &outcome.cards {
                    println!("  {} | {} | {}", name, domains, path);
                }
            }
            if !outcome.vector {
                eprintln!("(semantic channel off: no vectors — run `index --embed`)");
            }
        }
        "show" => {
            let vault = PathBuf::from(args.pos(1));
            let scope = args
                .value("scope")
                .unwrap_or_else(|| config::load(&vault).scope);
            match search::show(&vault, &args.pos(0), &scope, args.flag("local")) {
                Ok(text) => print!("{}", text),
                Err(e) => fail(&e),
            }
        }
        "neighbors" => {
            if args.positional.is_empty() {
                fail("usage: sb neighbors <ref> [VAULT] [--depth N] [--kind K] [--scope S] [--local]");
            }
            let vault = PathBuf::from(args.pos(1));
            let scope = args
                .value("scope")
                .unwrap_or_else(|| config::load(&vault).scope);
            let depth = args
                .value("depth")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(1);
            match search::neighbors(
                &vault,
                &args.pos(0),
                depth,
                args.value("kind").as_deref(),
                &scope,
                args.flag("local"),
            ) {
                Ok(text) => println!("{}", text),
                Err(e) => fail(&e),
            }
        }
        "impact" => {
            if args.positional.is_empty() {
                fail("usage: sb impact <ref> [VAULT] [--depth N] [--scope S] [--local]");
            }
            let vault = PathBuf::from(args.pos(1));
            let scope = args
                .value("scope")
                .unwrap_or_else(|| config::load(&vault).scope);
            let depth = args
                .value("depth")
                .and_then(|v| v.parse::<usize>().ok())
                .unwrap_or(3);
            match search::impact(&vault, &args.pos(0), depth, &scope, args.flag("local")) {
                Ok(text) => println!("{}", text),
                Err(e) => fail(&e),
            }
        }
        "hit" => {
            let vault = PathBuf::from(args.pos(1));
            let scope = args
                .value("scope")
                .unwrap_or_else(|| config::load(&vault).scope);
            match search::hit(
                &vault,
                &args.pos(0),
                &pairs(&args.values("param")),
                &pairs(&args.values("env")),
                args.flag("own"),
                &scope,
                args.flag("local"),
            ) {
                Ok(text) => println!("{}", text),
                Err(e) => fail(&e),
            }
        }
        "run" => {
            let depth = args.value("depth").unwrap_or_default();
            let question = args.value("question").unwrap_or_default();
            if depth.is_empty() || question.is_empty() {
                fail("usage: sb run --depth L1 --question \"...\" [--refs a b]");
            }
            match search::run(
                &root_of(&args),
                &depth,
                &question,
                &args.value("refs").unwrap_or_default(),
            ) {
                Ok(text) => println!("{}", text),
                Err(e) => fail(&e),
            }
        }
        "registry" => {
            match search::registry(
                &PathBuf::from(args.pos(1)),
                &args.pos(0),
                args.value("write").as_deref(),
            ) {
                Ok(text) => print!("{}", text),
                Err(e) => fail(&e),
            }
        }
        "audit" => {
            let root = root_of(&args);
            let cfg = config::load(&root);
            let stale = args
                .value("stale-days")
                .and_then(|v| v.parse().ok())
                .unwrap_or(cfg.stale_days);
            print!(
                "{}",
                audit::cmd_audit(&root, stale, args.flag("verify-urls"))
            );
        }
        "check" => {
            let (text, code) = check::cmd_check(&root_of(&args));
            print!("{}", text);
            exit(code);
        }
        "doctor" => {
            let (text, code) = ops::cmd_doctor(&root_of(&args));
            print!("{}", text);
            exit(code);
        }
        "serve" => exit(mcp::serve(&root_of(&args))),
        "mcp-config" => println!("{}", mcp::cmd_mcp_config(&root_of(&args))),
        "distill" => {
            let root = root_of(&args);
            let cfg = config::load(&root);
            match distill::cmd_distill(
                &root,
                args.value("run").and_then(|v| v.parse().ok()),
                args.value("file").as_deref(),
                args.value("plugin").as_deref(),
                args.value("domain").as_deref(),
                &args.value("refs").unwrap_or_default(),
                &args
                    .value("depth")
                    .unwrap_or_else(|| cfg.default_depth_promote.clone()),
            ) {
                Ok(text) => println!("{}", text),
                Err(e) => fail(&e),
            }
        }
        "install" => {
            let src = PathBuf::from(&args.pos(0));
            match pack::cmd_install(&src, &PathBuf::from(args.pos(1))) {
                Ok(text) => {
                    println!("{}", text);
                }
                Err(e) => fail(&e),
            }
        }
        "hook" => {
            if args.positional.len() < 2 {
                fail("usage: sb hook <plugin> <hook> [args...] (run inside the vault)");
            }
            let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            match sandbox::cmd_hook(&cwd, &args.pos(0), &args.pos(1), &args.positional[2..]) {
                Ok((text, code)) => {
                    print!("{}", text);
                    exit(code);
                }
                Err(e) => fail(&e),
            }
        }
        "gen-docs" => {
            let (text, code) = gendocs::cmd_gen_docs(&root_of(&args), args.flag("check"));
            println!("{}", text);
            exit(code);
        }
        other => {
            fail(&format!("unknown command '{}'", other));
        }
    }
}

/// Default vault root: first positional or ".".
fn root_of(args: &Args) -> PathBuf {
    PathBuf::from(args.pos(0))
}
