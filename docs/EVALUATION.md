# Evaluation (M6)

Run on 2026-12-09 against the real docs. Re-run with `python3 scripts/eval.py --ask` after `s247 update` and `s247 index`. The script is a manual check, not part of `cargo test`.

## Setup

- Corpus: one `s247 update` run with the defaults. It visited 500 pages (the page limit) in 517 s. 489 pages were stored, 2 were missing (404), 1 fetch failed, and 8 were skipped (not HTML, or no main content).
- Index: 3880 chunks embedded with `nomic-embed-text` (768 dimensions) in 41.7 s, with 0 failures.
- Models: Ollama 0.40.21 on an RTX 4060 PC (the development test box, not the target Mac); chat model `llama3.2`.
- Questions: [eval/questions.tsv](../eval/questions.tsv). It has 25 on-topic questions, each with its expected page, and 5 off-topic questions.

## Results

| Check | Result |
|---|---|
| Retrieval hit@1 | 23/25 (92%) |
| Retrieval hit@3 and hit@5 | 25/25 (100%) |
| MRR | 0.953 |
| Top score, on-topic questions | min 0.755, median 0.840 |
| Top score, off-topic questions | max 0.654, median 0.545 |
| `ask` gave a grounded answer (on-topic) | 25/25 |
| `ask` abstained (off-topic) | 5/5, without calling the LLM |
| `ask` latency | median 2.0 s, max 6.9 s |
| Peak memory of a search run (3880 vectors) | about 30 MB |

The default `retrieval.min_score` was raised from 0.5 to 0.70 based on this run. That value sits between the lowest on-topic score (0.755) and the highest off-topic score (0.654). Set it in `config.toml` under `[retrieval]` if your corpus behaves differently.

## Security review

- AI runs locally only. Every Ollama call goes through one client that accepts only loopback addresses, uses no proxy, and follows no redirects.
- Crawling stays inside `https://www.site24x7.com/help/`. Every redirect hop is checked against the same scope. robots.txt is honored, and the crawl fails closed when robots.txt can't be read.
- Prompt injection: each doc chunk is wrapped in tags that carry a per-request random nonce, and any copy of the tag inside the text is escaped. The model's output is cleaned: unknown `[n]` citations are dropped, and any URL that isn't one of the sources becomes `(link removed)`. The source list always comes from the database.
- `cargo audit` (advisory DB of 2026-12-09, 275 crates): 0 known vulnerabilities.
- `cargo test` is fully offline: only loopback fakes, never the real site and never port 11434.

## macOS

The release build is a single native binary (thin LTO, stripped; 10.7 MB on Linux x86_64). CI builds and tests on `macos-latest` (Apple Silicon) for pull requests, tags, and manual runs, and checks for `Mach-O 64-bit executable arm64`. For the manual Mac steps, see [INSTALL-macOS.md](INSTALL-macOS.md).
