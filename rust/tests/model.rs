//! Registry, envelope expansion, validation and L0 blockers:
//! ported from the former model tests.

mod common;

use sb::model::{card_problems, compute_spawned, expand, l0_blockers, load, validate};
use serde_json::{json, Map, Value};

fn fixture_root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("tests/fixtures/vault")
}

fn reg() -> sb::model::Registry {
    load(&fixture_root())
}

fn errors_of(atom: &Value, reg: &sb::model::Registry) -> Vec<String> {
    validate(atom, reg).0
}

fn expand_of(rel: &str, meta: Value, body: &str) -> Value {
    expand(rel, &meta, &reg(), body)
}

fn any_contains(list: &[String], needle: &str) -> bool {
    list.iter().any(|item| item.contains(needle))
}

#[test]
fn card_default_stability_applies() {
    let reg = reg();
    let atom = expand(
        "memory/school-platforms/exp-x-01.md",
        &json!({"type": "protocol", "domain": "school-platforms", "depth": "L2",
                "verdict": "works", "conf": 0.8}),
        &reg,
        "# Q",
    );
    assert_eq!(atom["stability"], "volatile"); // from the domain card
    let errors = errors_of(&atom, &reg);
    assert!(any_contains(&errors, "recheck"), "{:?}", errors);
}

#[test]
fn plain_file_is_a_seed_without_stability() {
    let reg = reg();
    let atom = expand("memory/inbox/seed-x.md", &json!({}), &reg, "a thought");
    assert_eq!(atom["type"], "seed");
    assert_eq!(atom["cls"], "seed");
    assert_eq!(atom["status"], "incubating");
    assert_eq!(atom["domain"], "inbox");
    assert_eq!(atom["stability"], Value::Null);
    assert_eq!(
        validate(&atom, &reg),
        (Vec::<String>::new(), Vec::<String>::new())
    );
}

#[test]
fn version_and_id_from_filename() {
    let atom = expand_of("memory/x/exp-a-v3.md", json!({"type": "protocol"}), "# T");
    assert_eq!(
        (
            atom["id"].as_str().unwrap(),
            atom["version"].as_i64().unwrap()
        ),
        ("exp-a", 3)
    );
}

#[test]
fn verified_reserved_for_protocols() {
    let reg = reg();
    let atom = expand(
        "memory/inbox/ev-1.md",
        &json!({"type": "event", "cls": "verified", "src": ["raw/x"]}),
        &reg,
        "",
    );
    let errors = errors_of(&atom, &reg);
    assert!(
        any_contains(&errors, "reserved for protocols"),
        "{:?}",
        errors
    );
}

#[test]
fn producer_cannot_be_verified() {
    let reg = reg();
    let atom = expand(
        "memory/school-platforms/exp-p-01.md",
        &json!({"type": "protocol", "domain": "school-platforms", "depth": "L2",
                              "verdict": "works", "conf": 0.8, "recheck": "2099-01-01",
                              "producer": "some-distiller"}),
        &reg,
        "",
    );
    let errors = errors_of(&atom, &reg);
    assert!(any_contains(&errors, "plugin-produced"), "{:?}", errors);
}

#[test]
fn invariant_requires_basis_except_observed() {
    let reg = reg();
    let event = expand(
        "memory/inbox/ev-2.md",
        &json!({"type": "event", "src": ["raw/x"]}),
        &reg,
        "",
    );
    assert_eq!(
        validate(&event, &reg),
        (Vec::<String>::new(), Vec::<String>::new())
    );
    assert_eq!(event["stability"], "invariant");
    let decision = expand(
        "memory/crm/dec-bad.md",
        &json!({"type": "decision"}),
        &reg,
        "",
    );
    let errors = errors_of(&decision, &reg);
    assert!(any_contains(&errors, "basis"), "{:?}", errors);
}

#[test]
fn card_can_forbid_invariant() {
    let reg = reg();
    let atom = expand(
        "memory/compliance/exp-c-01.md",
        &json!({"type": "protocol", "domain": "compliance", "depth": "L2", "verdict": "works",
                "conf": 0.8, "stability": "invariant", "basis": "trying anyway"}),
        &reg,
        "",
    );
    let errors = errors_of(&atom, &reg);
    assert!(
        any_contains(&errors, "forbids stability: invariant"),
        "{:?}",
        errors
    );
    // observed records stay grounded in src, not in the claim's stability choice
    let event = expand(
        "memory/compliance/ev-1.md",
        &json!({"type": "event", "domain": "compliance", "src": ["raw/x"]}),
        &reg,
        "",
    );
    assert_eq!(
        validate(&event, &reg),
        (Vec::<String>::new(), Vec::<String>::new())
    );
}

#[test]
fn version_bump_requires_changes() {
    let reg = reg();
    let atom = expand(
        "memory/school-platforms/exp-x-01-v2.md",
        &json!({"type": "protocol", "domain": "school-platforms", "depth": "L2",
                "verdict": "works", "conf": 0.8, "recheck": "2099-01-01"}),
        &reg,
        "",
    );
    let errors = errors_of(&atom, &reg);
    assert!(any_contains(&errors, "changes"), "{:?}", errors);
    let mut atom = atom;
    atom["changes"] = json!(["re-ran after app update"]);
    assert_eq!(
        validate(&atom, &reg),
        (Vec::<String>::new(), Vec::<String>::new())
    );
}

#[test]
fn conf_required_for_decisive_verdict_and_range() {
    let reg = reg();
    let atom = expand(
        "memory/school-platforms/exp-y-01.md",
        &json!({"type": "protocol", "domain": "school-platforms", "depth": "L2",
                              "verdict": "works", "recheck": "2099-01-01"}),
        &reg,
        "",
    );
    let errors = errors_of(&atom, &reg);
    assert!(any_contains(&errors, "requires 'conf'"), "{:?}", errors);
    let mut atom = atom;
    atom["conf"] = json!(2);
    let errors = errors_of(&atom, &reg);
    assert!(any_contains(&errors, "0..1"), "{:?}", errors);
}

#[test]
fn unknown_type_and_bad_status_enum() {
    let reg = reg();
    let unknown = expand(
        "memory/inbox/alien-1.md",
        &json!({"type": "alien"}),
        &reg,
        "",
    );
    let errors = errors_of(&unknown, &reg);
    assert!(any_contains(&errors, "unknown type"), "{:?}", errors);
    let atom = expand(
        "memory/school-platforms/exp-z-01.md",
        &json!({"type": "protocol", "domain": "school-platforms", "depth": "L2",
                              "verdict": "works", "conf": 0.8, "recheck": "2099-01-01",
                              "status": "banana"}),
        &reg,
        "",
    );
    let errors = errors_of(&atom, &reg);
    assert!(any_contains(&errors, "status"), "{:?}", errors);
}

fn map_of(pairs: Value) -> Map<String, Value> {
    pairs.as_object().unwrap().clone()
}

#[test]
fn l0_blockers_applicability_contract() {
    let reg = reg();
    let mut atom = expand(
        "memory/school-platforms/exp-k.md",
        &json!({"type": "protocol", "domain": "school-platforms", "depth": "L3",
                "verdict": "partial", "conf": 0.7, "stability": "volatile",
                "recheck": "2099-01-01", "parameters": {"country": "UZ", "platform": "k"}}),
        &reg,
        "",
    );
    assert_eq!(
        validate(&atom, &reg),
        (Vec::<String>::new(), Vec::<String>::new())
    );
    assert!(!l0_blockers(&atom, &Map::new(), &Map::new(), "2026-12-21").is_empty());
    let wrong = map_of(json!({"country": "KZ", "platform": "k"}));
    let blockers = l0_blockers(&atom, &wrong, &Map::new(), "2026-12-21");
    assert!(
        any_contains(&blockers, "'UZ' in memory, 'KZ'"),
        "{:?}",
        blockers
    );
    let good = map_of(json!({"country": "UZ", "platform": "k"}));
    assert!(l0_blockers(&atom, &good, &Map::new(), "2026-12-21").is_empty());
    // expired
    assert!(!l0_blockers(&atom, &good, &Map::new(), "2100-01-01").is_empty());
    // unresolved verdict is not an answer
    atom["verdict"] = json!("unresolved");
    let blockers = l0_blockers(&atom, &good, &Map::new(), "2026-12-21");
    assert!(
        any_contains(&blockers, "decisive verdict"),
        "{:?}",
        blockers
    );
}

#[test]
fn l0_blockers_env_drift_and_local() {
    let reg = reg();
    let mut atom = expand(
        "memory/school-platforms/exp-e.md",
        &json!({"type": "protocol", "domain": "school-platforms", "depth": "L3",
                "verdict": "works", "conf": 0.8, "stability": "env-bound",
                "env": {"engine": "2.0", "budget": 100}}),
        &reg,
        "",
    );
    assert_eq!(
        validate(&atom, &reg),
        (Vec::<String>::new(), Vec::<String>::new())
    );
    let env_ok = map_of(json!({"engine": "2.0", "budget": 100}));
    assert!(l0_blockers(&atom, &Map::new(), &env_ok, "2026-12-21").is_empty());
    let engine_ok = map_of(json!({"engine": "2.0"}));
    let blockers = l0_blockers(&atom, &Map::new(), &engine_ok, "2026-12-21");
    assert!(
        any_contains(&blockers, "env 'budget=100' not supplied"),
        "{:?}",
        blockers
    );
    let engine_bad = map_of(json!({"engine": "9.9", "budget": 100}));
    let blockers = l0_blockers(&atom, &Map::new(), &engine_bad, "2026-12-21");
    assert!(
        any_contains(&blockers, "env drift: engine"),
        "{:?}",
        blockers
    );
    // no --env supplied => env-bound protocol cannot close L0 (missing keys block)
    let blockers = l0_blockers(&atom, &Map::new(), &Map::new(), "2026-12-21");
    assert!(
        any_contains(&blockers, "env 'engine=2.0' not supplied"),
        "{:?}",
        blockers
    );
    assert!(
        any_contains(&blockers, "env 'budget=100' not supplied"),
        "{:?}",
        blockers
    );
    atom["local"] = json!(true);
    assert!(!l0_blockers(&atom, &Map::new(), &env_ok, "2026-12-21").is_empty());
    let mut local_session = Map::new();
    local_session.insert("__local".into(), json!(true));
    assert!(l0_blockers(&atom, &local_session, &env_ok, "2026-12-21").is_empty());
}

#[test]
fn env_bound_requires_env_object() {
    let reg = reg();
    let mut atom = expand(
        "memory/school-platforms/exp-e.md",
        &json!({"type": "protocol", "domain": "school-platforms", "depth": "L3",
                "verdict": "works", "conf": 0.8, "stability": "env-bound"}),
        &reg,
        "",
    );
    let errors = errors_of(&atom, &reg);
    assert!(
        any_contains(&errors, "env-bound requires 'env'"),
        "{:?}",
        errors
    );
    // an empty object does not pin anything either — at least one key
    atom["env"] = json!({});
    let errors = errors_of(&atom, &reg);
    assert!(
        any_contains(&errors, "env-bound requires 'env'"),
        "{:?}",
        errors
    );
}

#[test]
fn fragment_cannot_redefine_core_type() {
    let tmp = common::tmp_dir("fragment");
    common::write(
        &tmp,
        "schemas/entities/pack/new.json",
        &json!({"types": {"support-ticket": {
                      "class": "observed", "mutability": "current",
                      "defaults": {"status": "open", "stability": "volatile"},
                      "required": ["name"]}}})
        .to_string(),
    );
    let reg = load(&tmp);
    assert!(reg.types.contains_key("support-ticket"));
    assert!(reg.errors.is_empty(), "{:?}", reg.errors);
    common::write(
        &tmp,
        "schemas/entities/pack/bad.json",
        &json!({"types": {"protocol": {"class": "observed",
                                                 "mutability": "current"}}})
        .to_string(),
    );
    let reg = load(&tmp);
    assert!(any_contains(&reg.errors, "collides"), "{:?}", reg.errors);
    std::fs::remove_dir_all(&tmp).ok();
}

#[test]
fn card_problems_require_domains() {
    let problems = card_problems(&json!({"name": "x", "default_depth": "L2",
                                         "stability_default": "volatile"}));
    assert!(any_contains(&problems, "domains"), "{:?}", problems);
    assert!(card_problems(
        &json!({"name": "x", "domains": ["d"], "default_depth": "L2",
                                  "stability_default": "volatile"})
    )
    .is_empty());
}

#[test]
fn compute_spawned_is_inverse_of_from() {
    let mut atoms = vec![
        json!({"id": "seed-1", "from": []}),
        json!({"id": "exp-1", "from": ["seed-1"]}),
        json!({"id": "exp-2", "from": ["exp-1", "seed-1"]}),
    ];
    compute_spawned(&mut atoms);
    assert_eq!(atoms[0]["spawned"], json!(["exp-1", "exp-2"]));
    assert_eq!(atoms[1]["spawned"], json!(["exp-2"]));
    assert_eq!(atoms[2]["spawned"], json!([]));
}
