//! sb — Second Brain reference runtime (Rust).
//!
//! Commands: init · capture · promote · accept · index · search · show ·
//! neighbors · hit · run · registry · audit · check · doctor · serve ·
//! mcp-config · distill · install · hook · gen-docs.
//!
//! Tier A allowlist: memory/ only (+ --include). Plugin cards are indexed
//! separately as configuration, never as memory hits. raw/, docs/, staging/
//! are never indexed.

use sb::{
    audit, check, config, distill, facade, gendocs, mcp, ops, pack, plugins_reg, sandbox, search,
    store, update, VERSION,
};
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

/// Per-command allowed `(bool_flags, value_flags)`. Unknown flags are rejected
/// loudly instead of silently shifting positional arguments.
fn allowed_flags(cmd: &str) -> Option<(&'static [&'static str], &'static [&'static str])> {
    match cmd {
        "init" | "check" | "doctor" | "serve" | "mcp-config" => Some((&[], &["root"])),
        "install" => Some((&[], &["sha256", "registry", "root"])),
        "plugins" => Some((
            &[
                "no-exec",
                "refresh",
                "include-community",
                "submit",
                "dry-run",
            ],
            &[
                "type",
                "license",
                "limit",
                "registry",
                "repo",
                "url",
                "archive",
                "tags",
                "out",
                "registry-repo",
                "root",
            ],
        )),
        "capture" => Some((&[], &["domain", "root"])),
        "put" => Some((&["stage-only", "verify-urls"], &["json", "file", "root"])),
        "promote" => Some((&[], &["domain", "depth", "root"])),
        "accept" => Some((
            &["confirm-verified", "confirm-personal", "verify-urls"],
            &["domain", "root"],
        )),
        "index" => Some((&["embed"], &["include", "root"])),
        "search" => Some((
            &["history", "local", "l0", "cards", "verified", "unverified"],
            &[
                "domain", "type", "cls", "verdict", "depth", "scope", "limit", "env", "param",
                "root",
            ],
        )),
        "show" => Some((&["local"], &["scope", "root"])),
        "neighbors" => Some((&["local"], &["depth", "kind", "scope", "root"])),
        "impact" => Some((&["local"], &["depth", "scope", "root"])),
        "hit" => Some((&["own", "local"], &["param", "env", "scope", "root"])),
        "run" => Some((
            &[],
            &[
                "depth", "question", "refs", "root", "ask", "stage", "result",
            ],
        )),
        "registry" => Some((&[], &["write", "root"])),
        "audit" => Some((&["verify-urls"], &["stale-days", "root"])),
        "distill" => Some((
            &[],
            &[
                "run", "file", "plugin", "domain", "refs", "depth", "root", "ask",
            ],
        )),
        "hook" => Some((&[], &["root"])),
        "gen-docs" => Some((&["check"], &["root"])),
        "update" => Some((&["check", "force"], &["root"])),
        _ => None,
    }
}

fn parse_args<I: Iterator<Item = String>>(mut it: I) -> (String, Args) {
    let cmd = it.next().unwrap_or_else(|| {
        eprintln!(
            "usage: sb <command> [args]\ncommands: init capture put promote accept index search \
                   show neighbors impact hit run registry audit check doctor serve mcp-config distill \
                   install plugins hook gen-docs update"
        );
        exit(2);
    });
    let allowed = allowed_flags(&cmd);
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
        // For `sb hook <plugin> <hook> [args...]`, pass trailing args straight through.
        if cmd == "hook" && args.positional.len() >= 2 {
            args.positional.push(arg);
            continue;
        }
        if let Some(name) = arg.strip_prefix("--") {
            let (name, inline) = match name.split_once('=') {
                Some((n, v)) => (n.to_string(), Some(v.to_string())),
                None => (name.to_string(), None),
            };
            if let Some((bools, vals)) = allowed {
                let is_bool = bools.contains(&name.as_str());
                let is_val = vals.contains(&name.as_str());
                if !is_bool && !is_val {
                    fail(&format!("unknown flag '--{}' for command '{}'", name, cmd));
                }
                match inline {
                    Some(v) => {
                        if is_bool {
                            fail(&format!(
                                "flag '--{}' takes no value for command '{}'",
                                name, cmd
                            ));
                        }
                        args.flags.entry(name).or_default().push(v);
                    }
                    None if is_bool => {
                        args.flags.entry(name).or_default();
                    }
                    None => {
                        key = Some(name);
                    }
                }
            } else {
                args.positional.push(arg);
            }
        } else {
            args.positional.push(arg);
        }
    }
    if let Some(k) = key {
        fail(&format!("missing value for '--{}'", k));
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
             gen-docs update"
        );
        exit(2);
    }
}

fn run(cmd: String, rest: impl Iterator<Item = String>) {
    let (cmd, args) = parse_args(std::iter::once(cmd).chain(rest));
    let auto_update_mode = {
        let probe = args
            .value("root")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        config::load(&probe).auto_update
    };
    update::maybe_auto_update(&cmd, &auto_update_mode);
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
            let vault = vault_at(&args, 1);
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
            let vault = vault_at(&args, 2);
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
            let vault = vault_at(&args, 1);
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
            let vault = vault_at(&args, 1);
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
            let vault = vault_at(&args, 1);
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
            let vault = vault_at(&args, 1);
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
            let vault = vault_at(&args, 1);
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
            let vault = vault_at(&args, 1);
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
            if let Some(raw_ask) = args.value("ask") {
                let Some(ask_id) = raw_ask.parse::<i64>().ok() else {
                    fail("usage: sb run --ask <id> --stage <regulator|gather|verify|distill|write-back|abandon> --result \"...\" [--refs a b]");
                };
                let stage = args.value("stage").unwrap_or_default();
                let result = args.value("result").unwrap_or_default();
                match facade::advance(
                    &root_of(&args),
                    ask_id,
                    &stage,
                    &result,
                    &args.value("refs").unwrap_or_default(),
                ) {
                    Ok(text) => println!("{}", text),
                    Err(e) => fail(&e),
                }
                return;
            }
            let depth = args.value("depth").unwrap_or_default();
            let question = args.value("question").unwrap_or_default();
            if depth.is_empty() || question.is_empty() {
                fail(
                    "usage: sb run --depth L1 --question \"...\" [--refs a b] \
                     | sb run --ask <id> --stage <stage> --result \"...\"",
                );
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
                &vault_at(&args, 1),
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
                args.value("ask").and_then(|v| v.parse().ok()),
            ) {
                Ok(text) => println!("{}", text),
                Err(e) => fail(&e),
            }
        }
        "install" => {
            let src = args.pos(0);
            let sha = args.value("sha256");
            let reg_filter = args.value("registry");
            match pack::cmd_install_source_with_registry(
                &src,
                &vault_at(&args, 1),
                sha.as_deref(),
                reg_filter.as_deref(),
            ) {
                Ok(text) => {
                    println!("{}", text);
                }
                Err(e) => fail(&e),
            }
        }
        "plugins" => {
            let cfg = config::load(&root_of(&args));
            if !cfg.errors.is_empty() {
                fail(&cfg.errors.join("; "));
            }
            for w in &cfg.warnings {
                eprintln!("WARN {}", w);
            }
            let sub = args
                .positional
                .first()
                .map(String::as_str)
                .unwrap_or("search");
            let refresh = args.flag("refresh");
            let reg_filter = args.value("registry");
            let type_filter = args.value("type");
            let license_filter = args.value("license");
            let result = match sub {
                "search" => {
                    let query = if args.positional.len() > 1 {
                        args.positional[1..].join(" ")
                    } else {
                        String::new()
                    };
                    let limit = args
                        .value("limit")
                        .and_then(|s| s.parse::<usize>().ok())
                        .unwrap_or(10);
                    let opts = plugins_reg::SearchOpts {
                        query: &query,
                        type_filter: type_filter.as_deref(),
                        license_filter: license_filter.as_deref(),
                        registry_filter: reg_filter.as_deref(),
                        no_exec: args.flag("no-exec"),
                        include_community: args.flag("include-community"),
                        limit,
                        refresh,
                    };
                    plugins_reg::search_plugins_cfg(&cfg, &opts)
                }
                "info" => {
                    if args.positional.len() < 2 {
                        fail("usage: sb plugins info <id> [--registry <name>] [--refresh]");
                    }
                    plugins_reg::plugin_info_cfg(
                        &cfg,
                        &args.positional[1],
                        reg_filter.as_deref(),
                        refresh,
                    )
                }
                "publish" => {
                    let dir =
                        PathBuf::from(args.positional.get(1).map(String::as_str).unwrap_or("."));
                    let repo = args.value("repo").unwrap_or_default();
                    let dl_url = args.value("url");
                    let archive = args.value("archive").map(PathBuf::from);
                    let tags = args.value("tags").unwrap_or_default();
                    let out = args.value("out").map(PathBuf::from);
                    let reg_repo = args.value("registry-repo").unwrap_or_default();
                    let submit = args.flag("submit") && !args.flag("dry-run");
                    let opts = plugins_reg::PublishOpts {
                        dir: &dir,
                        repo: &repo,
                        download_url: dl_url.as_deref(),
                        archive: archive.as_deref(),
                        tags: &tags,
                        out_path: out.as_deref(),
                        submit,
                        registry_repo: &reg_repo,
                    };
                    plugins_reg::cmd_publish(&opts, &root_of(&args))
                }
                _ => {
                    let query = args.positional.join(" ");
                    let limit = args
                        .value("limit")
                        .and_then(|s| s.parse::<usize>().ok())
                        .unwrap_or(10);
                    let opts = plugins_reg::SearchOpts {
                        query: &query,
                        type_filter: type_filter.as_deref(),
                        license_filter: license_filter.as_deref(),
                        registry_filter: reg_filter.as_deref(),
                        no_exec: args.flag("no-exec"),
                        include_community: args.flag("include-community"),
                        limit,
                        refresh,
                    };
                    plugins_reg::search_plugins_cfg(&cfg, &opts)
                }
            };
            match result {
                Ok(text) => println!("{}", text),
                Err(e) => fail(&e),
            }
        }
        "hook" => {
            if args.positional.len() < 2 {
                fail("usage: sb hook <plugin> <hook> [args...] (run inside the vault)");
            }
            let cwd = args
                .value("root")
                .map(PathBuf::from)
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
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
        "update" => match update::cmd_update(args.flag("check"), args.flag("force")) {
            Ok(text) => println!("{}", text),
            Err(e) => fail(&e),
        },
        other => {
            fail(&format!("unknown command '{}'", other));
        }
    }
}

/// Default vault root: `--root` override, else first positional or ".".
fn root_of(args: &Args) -> PathBuf {
    vault_at(args, 0)
}

/// Vault root override (`--root <vault>`) with positional fallback.
fn vault_at(args: &Args, index: usize) -> PathBuf {
    args.value("root")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(args.pos(index)))
}
