# Research notes

[← README](../../README.md)

One-off investigation writeups that don't belong in the standing docs
(`ARCHITECTURE.md`, `CLI.md`, `MIGRATING.md`) but are worth keeping for the
next person who hits the same question.

| Date | Doc | Summary |
|------|-----|---------|
||||||| parent of 7655944 (test(embed): measure the chunks a per-collection section rule would keep (#294 Stage 1))
| 2026-12-10 | [section-embed-stage1.md](2026-12-10-section-embed-stage1.md) | #294 Stage 1: a per-collection section rule would drop whole documents from vector search (85.6% to 100% of documents have no matching heading on three real collections); do not build. |
| 2026-12-10 | [retrieval-variants-on-notes.md](2026-12-10-retrieval-variants-on-notes.md) | #296: M1 to M4 re-measured on 49 judged queries over real notes (closes the "not proven on notes" caveat). M1 changes nothing, M3's shown passage changes for 41% of vector-matched hits (not decidable by metrics), M2 at 64 tokens passes the written bar by a few queries and needs a second judged set before any knob ships; M4 unchanged. |
| 2026-12-09 | [setup-audit.md](2026-12-09-setup-audit.md) | Setup audit of the repo (8 lanes, two verifiers per finding): 78 of 82 findings survive; each has a disposition (fixed in #321, #324-#326, deferred, or filed as #316-#319). |
| 2026-11-25 | [search-and-indexing-idea-review.md](2026-11-25-search-and-indexing-idea-review.md) | Review of externally reported search and indexing ideas against the code: eight adopted and merged (#285-#292), three design issues (#293-#295), four measured on a public abstracts fixture (#296) with a do-not-build verdict that is not proven on notes, and a dropped list with reasons. |
| 2026-11-08 | [late-interaction-rerank.md](2026-11-08-late-interaction-rerank.md) | Decision on #129: no late-interaction (ColBERT-style) rerank stage for now. The cross-encoder already reranks the top 20 fusion candidates, per-token storage and a new fingerprint cost a lot, and nothing was measured. Lists the reopen conditions and the benchmark method. |
| 2026-11-08 | [chunk-merge-measurement.md](2026-11-08-chunk-merge-measurement.md) | Measured on a live 55,913-document index (#126, #245): a minimum-chunk merge pass would change 3, 14 and 3,460 documents at 200, 400 and 800 characters, and the 800-character rule needs a `CHUNK_STRATEGY_VERSION` bump and a re-embed. Recommendation: do not implement it. |
| 2026-10-28 | [scoped-vector-search-timings.md](2026-10-28-scoped-vector-search-timings.md) | Measured on a copy of a 57k-document index with `rqmd query --timings` (#152): per-hit SQLite lookups are 99% of a one-large-collection scoped query (a join plan that walks the collection per hit), ANN widening dominates a scope far from the query, and the draft of the follow-up issue. |
| 2026-10-27 | [external-collection-paths.md](2026-10-27-external-collection-paths.md) | Threat model for a project-local `.rqmd/` index whose collections point outside the project, the options compared, and the decision: warn for one release, then skip by default behind `--allow-external-paths` (design #148). |
| 2026-10-24 | [issue-triage-and-dependency-review.md](2026-10-24-issue-triage-and-dependency-review.md) | Triage of 85 externally reported search and indexing problems against rqmd, the dependency and advisory review (`cargo audit`, soak waivers, llama-cpp-2 skip) and the CI findings behind the 2026-10 CI changes. |
| 2026-10-13 | [performance-adoption.md](2026-10-13-performance-adoption.md) | Performance and quality changes shipped in 0.24.0 to 0.27.0, ideas filed as issues, and a measured quality and speed comparison of EmbeddingGemma-2 with the current model (not adopted). |
| 2026-10-04 | [issue-decisions.md](2026-10-04-issue-decisions.md) | Why #97 (filtered HNSW search), #100 (HNSW compaction), #105 (remote backend) and #106 (daemon model sharing) were closed `not_planned`, with the benchmark and source evidence. |
| 2026-09-27 | [adoption-assessment.md](2026-09-27-adoption-assessment.md) | Comparison of 54 externally reported search and indexing problems against rqmd, plus a from-scratch security audit of the four rqmd crates. Four security bugs and two correctness bugs shipped; twelve adoption candidates and five lower-severity security findings tracked as GitHub issues. |
| 2026-09-23 | [atdd-migration-index_rebuild-cluster.md](2026-09-23-atdd-migration-index_rebuild-cluster.md) | ATDD verdict table for the `index_rebuild` acceptance-test cluster (issue #66's scoped-rebuild regression). |
