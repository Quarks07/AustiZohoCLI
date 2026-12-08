#!/usr/bin/env python3
"""Manual retrieval and answer check for s247 (SPEC 9.18 and 12.7). Not part of `cargo test`.

It needs a crawled and indexed database and a running local Ollama.

    python3 scripts/eval.py                   # retrieval: hit@1/3/5, MRR, and score spread
    python3 scripts/eval.py --ask             # also run `s247 ask` and time it
    python3 scripts/eval.py --bin ./target/release/s247 --questions eval/questions.tsv

questions.tsv has one line per question: question <TAB> expected URL fragment.
Use `-` as the fragment for off-topic questions that the docs should not answer.
"""

import argparse
import json
import statistics
import subprocess
import sys
import time


def run_json(binary, args):
    proc = subprocess.run([binary, "--json", *args], capture_output=True, text=True, check=False)
    try:
        return json.loads(proc.stdout), proc.returncode
    except json.JSONDecodeError:
        return {"error": {"message": proc.stderr.strip() or "no JSON output"}}, proc.returncode


def load_questions(path):
    rows = []
    with open(path, encoding="utf-8") as handle:
        for line in handle:
            line = line.rstrip("\n")
            if not line or line.startswith("#"):
                continue
            question, expected = line.split("\t", 1)
            rows.append((question.strip(), expected.strip()))
    return rows


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--bin", default="./target/release/s247")
    parser.add_argument("--questions", default="eval/questions.tsv")
    parser.add_argument("--top-k", type=int, default=5)
    parser.add_argument("--ask", action="store_true", help="also run s247 ask and time each answer")
    args = parser.parse_args()

    rows = load_questions(args.questions)
    hits = {1: 0, 3: 0, 5: 0}
    reciprocal_ranks = []
    on_topic_top = []
    off_topic_top = []
    ask_times = []
    grounded_ok = 0
    abstain_ok = 0
    on_topic_count = sum(1 for _, expected in rows if expected != "-")
    off_topic_count = len(rows) - on_topic_count

    for question, expected in rows:
        result, code = run_json(args.bin, ["search", question, "--top-k", str(args.top_k)])
        if code != 0:
            print(f"ERROR  {question}: {result.get('error', {}).get('message')}")
            return 1
        results = result.get("results", [])
        top_score = results[0]["score"] if results else 0.0
        if expected == "-":
            off_topic_top.append(top_score)
            print(f"OFF    {top_score:.3f}  {question}")
        else:
            on_topic_top.append(top_score)
            rank = next((r["rank"] for r in results if expected in r["url"]), None)
            reciprocal_ranks.append(1.0 / rank if rank else 0.0)
            for k in hits:
                if rank is not None and rank <= k:
                    hits[k] += 1
            mark = f"rank {rank}" if rank else "MISS  "
            print(f"{mark:6} {top_score:.3f}  {question}")

        if args.ask:
            started = time.monotonic()
            answer, code = run_json(args.bin, ["ask", question])
            elapsed = time.monotonic() - started
            ask_times.append(elapsed)
            kind = answer.get("response_type", "error")
            if expected == "-" and kind == "insufficient_documentation":
                abstain_ok += 1
            if expected != "-" and kind == "documentation_grounded":
                grounded_ok += 1
            print(f"       ask {elapsed:5.1f}s  {kind}")

    print()
    if on_topic_count:
        for k, count in hits.items():
            print(f"hit@{k}: {count}/{on_topic_count} ({100 * count / on_topic_count:.0f}%)")
        print(f"MRR: {statistics.mean(reciprocal_ranks):.3f}")
        print(f"top score, on-topic:  min {min(on_topic_top):.3f}  median {statistics.median(on_topic_top):.3f}")
    if off_topic_count:
        print(f"top score, off-topic: max {max(off_topic_top):.3f}  median {statistics.median(off_topic_top):.3f}")
    if args.ask and ask_times:
        print(f"ask latency: median {statistics.median(ask_times):.1f}s  max {max(ask_times):.1f}s")
        if on_topic_count:
            print(f"grounded answers (on-topic): {grounded_ok}/{on_topic_count}")
        if off_topic_count:
            print(f"abstained (off-topic): {abstain_ok}/{off_topic_count}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
