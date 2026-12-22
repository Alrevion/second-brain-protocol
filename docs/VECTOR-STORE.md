# Vector Store Design

Version 0.4.3 · Companion to `MANIFESTO.md` §8. Changes since 0.4.0: `put` structured write gate,
index-boundary `model::validate` rejection/eviction, typed graph edges covering body
`[[wiki-links]]`, `from`, frontmatter `links` (`kind = 'link'`), `supersedes`, and automatic
bipartite `src` provenance edges (`kind = 'src'`); deduplicated reverse dependency `sb impact`
(atoms and provenance paths/URLs); `open_index_readonly` so read-only commands never create `.sb/`.

## 1. Principles

1. **Embed the distilled layer only — and scan only what IS the distilled layer.** The scan is an
   **allowlist**: `memory/` only (`examples/` joins via `--include examples`; demo protocols must
   never leak into production retrieval). `raw/`, `docs/`, `README`, `staging/`, `templates/` are
   never scanned. Plugin cards (`plugins/**/card.md`) are configuration, not atoms: they go to a
   separate `cards` table used for card selection and never appear as memory hits.
2. **One atom = one vector** (long notes split on H2 sections, title prepended; this is also the
   supported way to shard high-volume event streams). Document score is the **max over its
   chunks** — the best chunk represents the document.
3. **Two storage files, two lifetimes:**
   - `.sb/index.db` — **rebuildable cache** (documents, chunks, FTS, links, cards, vectors,
     index_meta). Losing it is a non-event: rebuild from the vault.
   - `.sb/state.db` — **persistent, machine-local** (L0 usage counters, L1+ run-log). Survives
     index rebuilds and model switches. Also gitignored: counters and run-log are advisory local
     state, never the memory itself — the durable memory is the protocols in git.
4. **Hybrid retrieval: two ranked channels + one bounded boost.** Full-text (two tokenizers,
   one ranked list each) and vectors are fused by RRF; the link graph contributes a capped
   **additive post-RRF boost**, not a third rank (see §5 — hubs must not win).
5. **Latest-only by default**: shadowed versions (version bumps and explicit revisions) are
   hidden from search; history surfaces only on explicit request (`--history`).
6. **Validity-aware ranking**: expired volatile facts AND drifted env-bound facts are down-ranked
   and flagged — never silently trusted.
7. **Counters live in `.sb/state.db`, not in Markdown.** L0 usage counters are incremented only
   by an explicit gate exit (`sb hit`) — never by search: retrieval is not an answer, and read
   operations must never dirty the git tree. Notes stay immutable between versions.
8. **Model-versioned embeddings**: every vector stores its model id and dimension; a model or
   chunker switch triggers a full re-index. Vectors from different models are never mixed.

## 2. Storage choice

| Option | When it wins | Verdict |
|---|---|---|
| **SQLite + pure-Rust cosine vectors** (two files, in-process) | personal scale (1k–100k chunks), portability, zero ops, no C extension | **default** — reference implementation |
| SQLite FTS5 alone (no vectors) | zero-dependency fallback; exact-string-heavy domains | built-in fallback, always available |
| sqlite-vec | SQLite-native ANN extension if ever plugged in externally | retriever-plugin upgrade path |
| LanceDB | larger corpora, columnar, Rust-native speed | retriever-plugin upgrade path |
| Qdrant / Weaviate | multi-machine, >1M vectors, team server | retriever-plugin upgrade path |

The retriever is a **plugin** (`docs/PLUGIN-SPEC.md` §2); the backend can be swapped without
touching the methodology. The core fallback for retrieval is deterministic and always available:
FTS5 + ripgrep over the Markdown — a retriever may be `fail-open` only because this fallback
exists.

## 3. Schema

```sql
-- ─────────────────────────── .sb/index.db (rebuildable cache) ───────────────────────────

-- documents: one row per Tier A atom (expanded frontmatter in meta)
CREATE TABLE documents(
  path TEXT PRIMARY KEY, hash TEXT NOT NULL,   -- sha256: change detection
  mtime REAL, title TEXT,
  meta TEXT,                                   -- JSON frontmatter, EXPANDED form
  doc_id TEXT, version INTEGER DEFAULT 1,      -- implied id + version (filename)
  shadowed INTEGER DEFAULT 0                   -- COMPUTED: newer version or explicit supersedes
);

-- chunks: atom = whole note, or H2 sections for long notes
CREATE TABLE chunks(id INTEGER PRIMARY KEY,
                    doc_path TEXT NOT NULL REFERENCES documents(path) ON DELETE CASCADE,
                    ordinal INTEGER, text TEXT NOT NULL, hash TEXT NOT NULL);

-- provenance graph — [[wiki-links]] + from + links (`link`) + supersedes + bipartite src (`src`)
-- typed directed edges, undirected at query (`dst` holds raw/... or URL for `kind = 'src'`)
CREATE TABLE links(src TEXT NOT NULL,
                   dst TEXT NOT NULL,
                   kind TEXT NOT NULL DEFAULT 'wiki',
                   PRIMARY KEY(src, dst, kind));

-- plugin cards: configuration, never memory hits
CREATE TABLE cards(path TEXT PRIMARY KEY, hash TEXT, name TEXT, domains TEXT,
                   meta TEXT, text TEXT);

-- index self-description (retriever contract, PLUGIN-SPEC §7)
CREATE TABLE index_meta(key TEXT PRIMARY KEY, value TEXT);
-- rows: index_version · chunker · embedding_model · embedding_dim · registry_hash · fts_trigram

CREATE VIRTUAL TABLE chunks_fts     USING fts5(text, tokenize='porter unicode61');
CREATE VIRTUAL TABLE chunks_fts_tri USING fts5(text, tokenize='trigram');
--   porter stems Latin only; trigram gives Cyrillic and substring recall.
--   Both are ranked channels; a SQLite without trigram support degrades to porter + vectors.
CREATE VIRTUAL TABLE cards_fts      USING fts5(text, tokenize='porter unicode61');
CREATE VIRTUAL TABLE cards_fts_tri  USING fts5(text, tokenize='trigram');

CREATE TABLE chunk_vectors(chunk_id INTEGER PRIMARY KEY, model TEXT NOT NULL,
                           dim INTEGER NOT NULL, vec BLOB NOT NULL);
--   little-endian float32 BLOB; exact cosine similarity in Rust (no external C extension required)
--   cleared cleanly whenever model or dimension changes (never mix models)

CREATE TABLE vec_cache(key TEXT PRIMARY KEY, model TEXT, dim INTEGER, vec BLOB);
--   keyed by sha256(model + "\0" + chunk text): re-indexing never re-bills unchanged text

-- ─────────────────────────── .sb/state.db (persistent, machine-local) ───────────────────

CREATE TABLE usage(path TEXT PRIMARY KEY, count INTEGER NOT NULL DEFAULT 0, last_used TEXT);
--   incremented ONLY by `sb hit` (the L0 gate exit), never by search

CREATE TABLE runs(id INTEGER PRIMARY KEY AUTOINCREMENT, ts TEXT, depth TEXT,
                  question TEXT, refs TEXT);
--   mandatory L1+ run-log lines (Answer gate, MANIFESTO §9)
```

`PRAGMA foreign_keys=ON` on every connection; the indexer additionally deletes chunks and links
of removed/changed documents explicitly — the cascade is the safety net, not the mechanism.

## 4. Indexing flow

```
scan: ALLOWLIST — memory/ only (+ --include, e.g. --include examples for demos).
      raw/, docs/, staging/, templates/, README are never scanned.
      plugins/**/card.md → separate cards table (configuration, not atoms).
      **/HOT.md (Tier 0) is never indexed — the agent reads it directly.
  → sha256 per file; unchanged → skip (incremental)
  → tolerant parse (strict: malformed frontmatter is reported, never silently dropped)
  → EXPAND defaults (type registry: status, stability, cls, scope, domain, id, version, title;
      stability falls back to the domain card's stability_default) → documents.meta stores the
      EXPANDED form — filters (--type seed, --domain inbox, scope, cls=verified) work without
      re-deriving defaults at query time → chunk (whole note, or H2 sections, title prepended)
  → FTS5: full rebuild of porter + trigram tables
  → links: rebuilt cleanly on each index — [[wiki-links]] (`wiki`), `from` (`from`),
      frontmatter `links` (`link`), `supersedes` (`supersedes`), and bipartite `src` (`src`
      pointing to normalized `raw/...` paths or exact URLs)
  → shadowed: COMPUTED — same id with a higher filed version, plus ids named by another atom's
      `supersedes`; never edits a file
  → embeddings (--embed): POST /api/embed {model, input} (legacy /api/embeddings fallback);
      LOCAL GATE: when the configured provider is cloud (OPENAI_API_KEY), atoms with
      local: true are never embedded — FTS5 only; to give local atoms vectors, make a local
      provider (SB_EMBED_URL / Ollama) THE configured provider;
      vec_cache keyed by model+text → unchanged chunks never re-bill;
      model/dim change → clear + rebuild chunk_vectors (never mix models)
  → index_meta: index_version · chunker · embedding_model · embedding_dim · registry_hash
      (sha256 of type-registry.json + pack fragments; on change → re-expand documents.meta for
      ALL docs — a new pack changes defaults, not just files)
```

Providers (first available wins, both via `ureq` with TLS):

| Provider | Trigger | Endpoint |
|---|---|---|
| Ollama (local, free) | `SB_EMBED_URL` set — **base url** (default `http://localhost:11434`) | `/api/embed {model, input}`; legacy `/api/embeddings` as fallback |
| OpenAI | `OPENAI_API_KEY` set | `v1/embeddings`, `text-embedding-3-small` (1536d) |

Model guidance: local `nomic-embed-text` (768d) is the privacy default; API models give quality at
per-token cost. The model id is stored on every vector and in `index_meta` (principle 8).

## 5. Retrieval

```
query → tokenize
  ├─ FTS porter: BM25 top-K (AND of quoted tokens; fall back to OR on empty)  [ranked channel 1]
  ├─ FTS trigram: same procedure (Cyrillic, typos, substring recall)          [ranked channel 1b]
  ├─ vec: cosine top-K (only if embeddings exist)                             [ranked channel 2]
→ fuse: RRF over the channel ranks, score = Σ_i 1/(60 + rank_i)
         document score = max over its chunks
→ graph boost (additive, post-RRF, bounded — NOT a third rank):
      for each candidate d:  boost(d) = 0.3 × max_seed_score(edge) / log2(2 + degree(d))
      · degree = in + out (traversal is undirected) — L4 parents and summary notes
        with many outgoing links decay too, not just classic in-hubs
      · max over edges — a hub collecting many edges does not stack boosts
      · degree decay — hubs lose power as their degree grows
      · cards are not in the atom graph at all (separate table, no boost path)
      · boost is capped at 0.3 × the top seed score
→ filter:  --domain --verdict --depth --type --cls  (exact, from documents.meta)
→ trust pass: local: true atoms hidden unless the session is marked local (--local);
              scope is INCLUSIVE: session client:acme sees work + client:acme —
              never private, never other clients
→ class gate (--l0): an L0 exit requires cls=verified + not shadowed + freshness
              + APPLICABILITY: every protocol `parameters` key supplied via --param and equal.
              Own-record classes (decision / value / commitment / observed) answer labeled,
              never as verified; seeds never answer.
→ latest-only: shadowed computed at index time, hidden by default
              (--history pulls version history)
→ validity: volatile with recheck < today → ×0.5 + flag ⚠ EXPIRED
            env-bound: the CURRENT environment is supplied as --env key=value (repeatable);
            env (object) is compared by intersecting keys with --env; any mismatch
            → ×0.5 + flag ⚠ ENV_DRIFT. Without --env no drift is claimed — absence of
            evidence is not drift.
→ usage:   NOT incremented here — `sb hit <id> --param …` is the only counter write
           (L0 exit, into .sb/state.db), and it re-checks the same gate
→ top-N projection (ENVELOPE §7): id | cls | depth | verdict | conf | flags | title
```

`--cards` additionally runs the card index and prints matching domain cards in a separate
section: card selection is a QUESTION-stage concern, not a memory hit.

## 6. Operations

| Task | Command |
|---|---|
| Incremental index (Tier A allowlist) | `sb index .` |
| Demo protocols included | `sb index . --include examples` |
| Index with embeddings | `sb index . --embed` |
| Search | `sb search "push notifications" --domain school-platforms --limit 5` |
| L0-only search with applicability | `… search "eduportal" --l0 --param country=UZ` |
| Domain-card selection | `… search "sanctions" --cards` |
| Version history included | `… search "…" --history` |
| Env-bound drift check | `… search "…" --env engine=2.4.1 --env budget=1000000` |
| Full atom | `sb show exp-eduportal-uz-01` |
| Graph neighborhood (incl. `link`, `src`) | `sb neighbors exp-eduportal-uz-01 --depth 2 --kind src` |
| Blast radius / reverse deps (atom or `src`) | `sb impact exp-eduportal-uz-01 --depth 3` |
| Register an L0 exit (gate-checked) | `sb hit exp-… --param country=UZ` |
| L1 run-log line (Answer gate) | `sb run --depth L1 --question "…"` |
| Materialized registry view | `sb registry experiment-engine --write memory/experiment-engine/tried-methods.md` |
| Double-loop metrics | `sb audit .` |
| Validate manifests + frontmatter + versions | `sb check .` |
| Docs/schema drift gate | `sb gen-docs . --check` |

## 7. Evaluation (so the index stays honest)

- **Golden set**: (query → expected path) pairs in `rust/tests/golden/golden.json`; M0 ships 6 seed
  pairs over the fixture corpus, to be grown to 20–50 as the vault grows; recall@5 is asserted
  by `rust/tests/golden.rs`. When a chunker or model changes, the golden set is the referee.
- **Drift alarms**: when the index exists, a note edited but absent from it (hash mismatch on
  read) is a hard error in `check`, not a warning — stale indexes are the classic silent failure.
- **Clean checkout**: `.sb/` is gitignored, so a fresh clone has no index. `check` without an
  index does not fail the pipeline: it prints a notice ("no index — run `sb index`") and skips
  drift alarms only. For full coverage fix the CI order as `sb index . && sb check .`.
- **Docs drift**: `sb gen-docs --check` fails when `docs/ENVELOPE.md` no longer matches the
  schemas — the same "gates over prompts" rule applied to our own documentation.

## 8. Scale notes

Personal-scale assumptions: ≤ 100k chunks, ≤ 1 GB index, single user. At that size SQLite +
pure-Rust exact cosine similarity answers in milliseconds and the whole index fits in one portable
file with zero external extensions. The moment a team/server enters the picture, the retriever
plugin moves to Qdrant — the methodology (manifesto §3–§8) does not notice.
