# S247: local AI-powered Site24x7 documentation CLI

The user provided this product brief on 2026-12-08. [SPEC.md](SPEC.md) describes how it is built.

## 1. Project overview

S247 is a Rust command-line assistant for Zoho Site24x7 documentation. It runs on local AI models.

It helps developers and employees find, search, understand, and use Site24x7 documentation without clicking through many documentation pages.

It uses Retrieval-Augmented Generation (RAG) with locally running AI models to give relevant answers grounded in the documentation, directly in the terminal.

## 2. Requirements

- Documentation scope: official, approved Site24x7 documentation.
- Language: Rust.
- AI: only locally running models. No external AI APIs.
- Interface: command line.
- Storage: local SQLite database.
- AI runtime: Ollama.
- Distribution: a standalone native executable.

## 3. Problem

Site24x7 has a large set of docs covering monitoring, configuration, troubleshooting, integrations, and product features. Developers search them by hand, moving across many pages to find what they need. General AI assistants may not know specific Site24x7 features accurately or may be out of date.

S247 keeps a local documentation knowledge base and gives a smart way to find and explain the relevant information.

## 4. Proposed solution

A Rust CLI collects approved Site24x7 docs and extracts the useful content. It splits that content into smaller sections, turns each section into a vector with a local embedding model, and stores everything in a local database.

For a question, it finds the most relevant sections and gives them to a local language model. The model writes an answer with source references. Direct documentation search works without the language model.

## 5. Technology stack

| Technology | Purpose |
|---|---|
| Rust | Core application |
| Cargo | Build and dependency management |
| Clap | CLI commands and argument parsing |
| Reqwest | HTTP |
| Scraper | HTML parsing and extraction |
| Rusqlite / SQLite | Local knowledge and vector storage |
| Serde / Serde JSON | Serialization and JSON |
| SHA-256 | Change detection for the docs |
| Tracing | Logging |
| Ollama | Local model runtime |
| Nomic Embed Text | Embeddings |
| Llama 3.2 | First candidate for answer generation |
| Cosine similarity | Semantic retrieval |
| RAG | Answers grounded in the docs |

## 6. Architecture

There are two pipelines.

Ingestion and indexing: Site24x7 docs → web crawler → HTML extraction and cleaning → chunking → local embedding model → SQLite knowledge base. This runs when the docs are collected, updated, or indexed, not on every question.

Question answering: user question → query embedding → semantic retrieval → ranked relevant chunks → context construction → local language model → answer, instructions, and source references in the terminal.

## 7. Core components

CLI interface, configuration manager, web crawler, URL validator, HTML extractor, content cleaner, document chunker, database manager, embedding engine, retrieval engine, context builder, answer generator, status manager.

## 8. Expected commands

| Command | Function |
|---|---|
| `s247 --help` | Commands and usage |
| `s247 --version` | Version |
| `s247 ask "question"` | Answer grounded in the docs |
| `s247 search "topic"` | Relevant documentation sections |
| `s247 explain "feature"` | Detailed explanation of a feature |
| `s247 chat` | Interactive documentation conversation |
| `s247 update` | Collect and refresh approved docs |
| `s247 index` | Embeddings for new or changed docs |
| `s247 docs list` | Locally stored docs |
| `s247 docs show 1` | One document |
| `s247 status` | Application, database, and AI readiness |
| `s247 config show` | Effective configuration |

Example (illustrative only; real steps and sources must come from the retrieved docs):

```text
$ s247 ask "How do I configure server monitoring?"

S247 — Documentation Assistant

Server monitoring helps track server availability, performance and resource utilization.
Configuration:
1. Select the appropriate server monitor.
2. Install the required monitoring agent.
3. Configure monitoring parameters.
4. Configure thresholds and notifications.
5. Verify monitoring data collection.

Sources:
[1] Server Monitoring Documentation
[2] Server Agent Installation Guide

AI inference: Local Ollama
Response type: Documentation-grounded
```

## 9. Roadmap

1. Rust CLI foundation: commands, config, logging, error handling, executable.
2. Documentation ingestion: crawling, URL validation, robots policy, HTTP fetching, extraction, cleaning, heading-aware chunking, SQLite, incremental updates.
3. Embeddings and semantic retrieval: Ollama embeddings, persisted vectors, cosine similarity.
4. Local RAG: context construction and a local LLM with source citations.
5. Complete CLI: all commands, interactive chat, formatted output, config options, structured responses for external tools.
6. Testing and distribution: retrieval accuracy, answer correctness, latency, resource use, security, cross-platform checks, and an installable native executable.

## 10. Engineering features

- Local inference: questions and retrieved docs stay in the local inference environment.
- Incremental updates: only changed docs are reprocessed.
- Embedding reuse: valid embeddings are kept, not regenerated.
- Source attribution: answers cite the original docs.
- Controlled crawling: only authorized sources are collected.
- Hallucination mitigation: answers use only the retrieved docs and say when the evidence is not enough.
- Offline use: indexed docs can be searched without internet when the local models are present.
- Modular architecture: components can change independently.
- Native distribution: no JVM needed.

## 11. Future extensions (optional)

MCP-compatible assistant integration, hybrid keyword and semantic search, command autocompletion, documentation filtering, structured JSON responses, and other developer tools.

## 12. Objective

A reliable, lightweight, local Site24x7 documentation intelligence system in Rust. In simple terms, it is a local AI assistant that specializes in Site24x7 documentation.

The earlier Java milestones are a reference only. Their completion does not mean the Rust version has those features built or tested.
