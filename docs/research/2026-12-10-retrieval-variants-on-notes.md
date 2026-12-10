# Retrieval variants M1 to M4, re-measured on judged queries over notes (2026-12-10)

Closes the open measurement in [#296](https://github.com/tylern91/rqmd/issues/296). The 2026-11-25 review ([search-and-indexing-idea-review.md](2026-11-25-search-and-indexing-idea-review.md)) measured M1 to M3 on a public abstracts fixture and wrote "not proven on notes" beside every do-not-build. This note re-runs them on judged queries over real Markdown notes.

## Corpus and judgements

- **Corpus:** three Markdown collections of the index in use (agent memory notes, platform and runbook docs, product specs). The index was cloned with `cp -c` into a scratch directory; every run was read-only (`rqmd eval --judgements`), and `update` and `embed` were never run on the clone.
- **Sample:** 50 notes drawn with a fixed seed (42), 20 from the first collection, 15 from each of the others, files of 600 to 40,000 bytes, with index files (`MEMORY.md`, `README.md`, `CHANGELOG.md`, `AGENTS.md`, `CLAUDE.md`) left out. Each path was checked to exist and to appear in `rqmd ls` before use.
- **Judgements:** the notes came first, the queries second. For each sampled note an author read it and wrote one query a person who half-remembers the note would type (4 to 19 words; about half paraphrase, some keyword-style). One note was skipped as an index page, leaving **49 queries with one relevant document each**. Because the queries start from a document, a second note that answers equally well is not credited. That lowers every absolute number and affects the baseline and each variant alike.
- **Privacy:** the judgement file lives outside the repository. This note carries no query text and no file names.

## Method

One binary carries all three variants, each switched on by an environment variable and unchanged when unset. The code is on branch `research/m296-variants` (one commit on top of `main` at 6e44e9d: `fts.rs`, `store.rs` and the `rqmd-llm` crate, +94/-4 lines). Every run used the same index clone, `RQMD_QUERY_CACHE=0` and `RTK_DISABLED=1`:

```
RQMD_INDEX_DIR=<index clone> [VARIABLES] rqmd eval --judgements <judgements.jsonl> --mode hybrid --json
```

Hybrid runs have query expansion and reranking on, k=10. Variables: M1 `RQMD_EXPAND_LEX_FILTER=1`, M2 `RQMD_EXPAND_MAX_TOKENS=<n>`, M3 `RQMD_PASSAGE_FROM_VECTOR=1` with `RQMD_PASSAGE_FROM_VECTOR_STATS=1`. M4 was not re-run (see below).

## Baseline

| Mode | nDCG@10 | MRR@10 | Recall@10 | Hit@10 | Mean latency |
|---|---|---|---|---|---|
| bm25 | 0.3848 | 0.3329 | 0.5510 | 0.5510 | 11 ms |
| hybrid | 0.4284 | 0.3229 | 0.7755 | 0.7755 | 22.1 s |

Two hybrid baseline runs gave identical metrics and identical per-query nDCG on all 49 queries, so the metrics show **no run-to-run noise**: any difference below is a real difference in what the variant returns. Latency is not that stable. The first baseline run (mean 28.0 s) overlapped a cargo build, so latency comparisons use the second, quiet run (22.1 s), and rest on a single quiet baseline run. Hybrid finds many more documents than BM25 (Hit@10 +0.2245, nDCG@10 +0.0437) but its MRR@10 is 0.0100 lower: the first relevant hit sits slightly lower on average.

## Results

| # | Variant | Metrics vs hybrid baseline | Count | Latency (mean) | Verdict |
|---|---|---|---|---|---|
| M1 | Drop `lex:` expansion lines that share no content term with the query | identical on all four metrics, every query | the filter dropped 1 of 28 `lex:` lines over 49 queries | +5.7% (23.4 s) | do-not-build, scoped to this 49-query set |
| M2 | `RQMD_EXPAND_MAX_TOKENS=512` (default 256) | nDCG@10 +0.0290, MRR@10 +0.0205, Recall@10 and Hit@10 +0.0612 | 5 queries changed: 4 better, 1 worse; hits gained 3, lost 0 | +27.7% (28.2 s) | fails the latency bar |
| M2 | `RQMD_EXPAND_MAX_TOKENS=64` | nDCG@10 +0.0194, MRR@10 +0.0181, Recall@10 and Hit@10 +0.0204 | 8 queries changed: 6 better, 2 worse; hits gained 1, lost 0 | -7.2% (20.5 s) | passes the written bar; not yet confirmed |
| M3 | Show the passage from the chunk the vector search matched | identical (document-level metrics cannot see a passage change) | of 490 hits, 216 same, 148 different, 126 with no vector hit | +11.9% (24.7 s) | not decidable from these metrics |
| M4 | Keep sections of short instruction files as separate chunks | not re-measured | count from 2026-11-25 stands: +0.23% chunks | n/a | do-not-build for now |

## What the numbers support

- **M1.** On notes the filter removes almost nothing (1 of 28 lines), so the ranking cannot change. This is a measured null on this set, not a proof for every corpus. The latency difference is within what a single run shows.
- **M2.** Both budgets improve every aggregate metric and neither lowers one, which is the written bar apart from latency. But the evidence is small: at 64 tokens six queries moved up (one of them gained a hit) and two moved down; at 512 three queries gained a hit and one moved down. A two-sided exact sign test on the paired up and down queries gives p about 0.29 (6 against 2) and p about 0.38 (4 against 1), so neither result is separable from chance on 49 queries. A larger budget also costs time (+27.7%), which fails the bar. A smaller budget is faster (-7.2%) and still better here, which is plausible if long expansions add weak keyword and hypothetical-document lines. That reading is a guess, not measured. The gain is also larger than on the abstracts fixture (there N=64 moved nDCG@10 by +0.0003), so it is the notes corpus, not the knob, that decides.
- **M3.** The passage shown would change for 40.7% of hits that have a vector match (148 of 364), against 0 of 500 on the abstracts. Whether the changed passage is better is not something nDCG, MRR, recall or hit rate can say; it needs a small set of snippet labels. Until then the change is neither shown to help nor to hurt.
- **M4.** Re-measuring would need a re-embed of the changed chunks, which is not allowed on a clone of the live index. The 2026-11-25 count stands.

## Decisions

- **M1: do not build.** Reopen if a corpus where the filter drops a meaningful share of lines shows a metric change.
- **M2: do not change the default.** Add `RQMD_EXPAND_MAX_TOKENS` as an opt-in setting only after a second, independent set of judged queries (new sample, new authors) confirms the gain at 64 tokens (proposed bar: at least 8 better and at most 1 worse query out of 49). The expansion cache keys on prompt and model, not on the budget, so the setting must be added to its key or the cache must be off when the variable is set. Tracked in [#333](https://github.com/tylern91/rqmd/issues/333).
- **M3: do not build yet.** Reopen when snippet labels exist for about 50 hits where the passage differs.
- **M4: unchanged.**

## Limits

- 49 queries over one corpus and one seed. One relevant document per query. The queries were written by Claude agents, so their paraphrase style may differ from a person's.
- Latency comes from one quiet baseline run; the machine was otherwise idle but not isolated.
- BM25 and hybrid use the same documents, so the BM25 line also bounds how hard the queries are for keyword search.

## Reproducing

`git rev-list --count main..research/m296-variants` is 1 on the day of writing, and the branch is on `origin`. Build it with its own `CARGO_TARGET_DIR`, confirm the binary holds the variables (`strings <binary> | rg RQMD_EXPAND_LEX_FILTER`), clone an index with `cp -c`, write a judgement file in the format of [CLI.md](../CLI.md#evaluating-search-quality), and run the command above for the baseline and each variant. The judgement file used here is not published because it describes private notes.
