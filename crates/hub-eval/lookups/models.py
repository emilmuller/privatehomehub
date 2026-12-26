# /// script
# requires-python = ">=3.11,<3.14"
# dependencies = ["torch", "sentence-transformers>=6.1", "transformers", "numpy", "mteb", "psutil", "pillow", "torchvision"]
#
# [[tool.uv.index]]
# name = "pytorch"
# url = "https://download.pytorch.org/whl/cu128"
# explicit = true
#
# [tool.uv.sources]
# torch = { index = "pytorch" }
# torchvision = { index = "pytorch" }
# ///
"""Compares models that read texts for the search, before the hub gets one of them.

    uv run models.py embed <model on Hugging Face> [--write] [--slow] [--norwegian] [--only names] [--device cpu]
    uv run models.py rerank <model for meaning> <model that reranks> [--slow]

Every run prints one line of JSON for each thing it measured. `--write` keeps the numbers a model makes of the questions
and texts here in `vectors/`, so that the search can be tried with them where the model cannot run. `--slow` measures
the speed on four threads of the processor, and `--norwegian` runs the public benchmarks for Norwegian. `--only` reads
one of the homes and measures no speed.

It says nothing about single questions of `held_out.json`, see the README.
"""

import argparse
import base64
import json
import time
from pathlib import Path

import numpy as np

HERE = Path(__file__).parent
HOMES = ("practice", "names", "lived_in", "held_out")

# What some models want to read before a question or a text. Others bring it along.
ASK = "Instruct: Given a web search query, retrieve relevant passages that answer the query\nQuery: "
BEFORE = {
    "intfloat/multilingual-e5-small": ("query: ", "passage: "),
    "microsoft/harrier-oss-v1-270m": (ASK, ""),
    "microsoft/harrier-oss-v1-0.6b": (ASK, ""),
}

# The models that only run with code of their own, each with the revision whose code somebody has read. No other model
# may bring code along: it would run with the rights of whoever compares the models.
OWN_CODE = {
    "perplexity-ai/pplx-embed-v1-0.6b": "2c4d510dd4a732063c31a0f70193e35067b51fd8",
}


def how_to_load(name, device):
    import torch
    from transformers import AutoConfig

    whose = {"trust_remote_code": name in OWN_CODE, "revision": OWN_CODE.get(name)}
    # The numbers inside these kinds of models do not fit into half precision, whatever the model is called.
    kind = AutoConfig.from_pretrained(name, **whose).model_type
    half = device == "cuda" and not any(large in kind for large in ("gemma", "pplx"))
    return {**whose, "device": device, "model_kwargs": {"dtype": torch.float16 if half else torch.float32}}


def say(**what):
    print(json.dumps(what, ensure_ascii=False), flush=True)


def home(name):
    return json.loads((HERE / f"{name}.json").read_text(encoding="utf-8"))


def written(text):
    # As `with_its_place` in hub-search writes it.
    lines = (text.get(part, "").strip() for part in ("title", "within", "name", "text"))
    return "\n".join(line for line in lines if line)


class Reader:
    def __init__(self, name, device):
        from sentence_transformers import SentenceTransformer

        self.name = name
        self.model = SentenceTransformer(name, **how_to_load(name, device))
        self.model.max_seq_length = min(self.model.max_seq_length or 1024, 1024)

    def read(self, texts, is_question, at_once=16):
        how = {"batch_size": at_once, "normalize_embeddings": True, "convert_to_numpy": True}
        if self.name in BEFORE:
            before = BEFORE[self.name][0 if is_question else 1]
            vectors = self.model.encode([before + text for text in texts], prompt="", **how)
        else:
            read = self.model.encode_query if is_question else self.model.encode_document
            vectors = read(texts, **how)
        if not np.isfinite(vectors).all():
            raise ValueError(f"{self.name} made something that is not a number")
        return vectors.astype(np.float32)


def count(home, order):
    """`order` gives the places of the texts for each question, the best first."""
    kinds = {}
    for question, places in zip(home["questions"], order):
        if question["find"]:
            ids = [home["texts"][place]["id"] for place in places]
            place = next((n for n, id in enumerate(ids) if id in question["find"]), 999)
            for kind in (question["tests"], "all"):
                kinds.setdefault(kind, []).append((place == 0, place < 5, 1 / (place + 1)))
    return {
        kind: {"asked": len(all), "first": round(100 * np.mean([a for a, _, _ in all])),
               "five": round(100 * np.mean([b for _, b, _ in all])), "mrr": round(float(np.mean([c for *_, c in all])), 3)}
        for kind, all in sorted(kinds.items())
    }


def allowed(home, question):
    audiences = home["viewers"][question["who"]]
    return np.array([text["audience"] in audiences for text in home["texts"]])


def embed(args):
    reader = Reader(args.model, args.device)
    dims = None
    for name in [args.only] if args.only else HOMES:
        all = home(name)
        texts = reader.read([written(text) for text in all["texts"]], False)
        questions = reader.read([question["words"] for question in all["questions"]], True)
        dims = texts.shape[1]
        close = questions @ texts.T
        order, right, wrong, nothing = [], [], [], []
        for n, question in enumerate(all["questions"]):
            may = allowed(all, question)
            order.append([int(place) for place in np.argsort(-close[n]) if may[place]])
            is_right = np.array([text["id"] in question["find"] for text in all["texts"]])
            wrong.extend(close[n][may & ~is_right])
            if question["find"]:
                right.append(close[n][may & is_right].max())
            else:
                nothing.append(close[n][may].max())
        some = {"right": right, "wrong": wrong, "best of nothing": nothing}
        spread = {kind: [round(float(np.percentile(some[kind], p)), 3) for p in (5, 50, 95)] for kind in some}
        say(model=args.model, home=name, dims=dims, counts=count(all, order), closeness=spread)
        if args.write:
            pack = lambda vectors: [
                base64.b64encode(np.round(v / np.abs(v).max() * 127).astype(np.int8).tobytes()).decode() for v in vectors
            ]
            folder = HERE / "vectors"
            folder.mkdir(exist_ok=True)
            what = {"model": args.model, "texts": pack(texts), "questions": pack(questions)}
            (folder / f"{args.model.split('/')[-1]}.{name}.json").write_text(json.dumps(what), encoding="utf-8")
    if args.only:
        return
    texts = [written(text) for text in home("practice")["texts"]]
    texts = [(text + "\n" + texts[(n + 1) % len(texts)] + "\n" + texts[(n + 2) % len(texts)])[:1000] for n, text in enumerate(texts)]
    began = time.time()
    reader.read(texts * 8, False, 64)
    say(model=args.model, device=args.device, texts_per_second=round(len(texts) * 8 / (time.time() - began), 1))
    if args.slow:
        slow(args.model, texts)
    if args.norwegian:
        norwegian(reader, args.model)


def slow(name, texts):
    import psutil
    import torch

    torch.set_num_threads(4)
    before = psutil.Process().memory_info().rss
    reader = Reader(name, "cpu")
    reader.read(texts[:4], False, 4)
    began = time.time()
    reader.read(texts, False, 8)
    each = (time.time() - began) / len(texts)
    began = time.time()
    for question in home("practice")["questions"][:20]:
        reader.read([question["words"]], True, 1)
    memory = (psutil.Process().memory_info().rss - before) / 1e6
    say(model=name, device="4 threads", texts_per_second=round(1 / each, 1),
        ms_per_question=round((time.time() - began) * 50, 1), memory_mb=round(memory))


def norwegian(reader, name):
    import mteb

    class Wrapped:
        """What mteb asks for, with the questions read as questions."""

        mteb_model_meta = mteb.get_model_meta(name) if name in {meta.name for meta in mteb.get_model_metas()} else None

        def encode(self, inputs, *, prompt_type=None, **_):
            texts = [text for batch in inputs for text in batch["text"]]
            # Some are long, and 64 of them at once are too much for the card with a model of 4B.
            return reader.read(texts, getattr(prompt_type, "value", prompt_type) == "query", 16)

        def similarity(self, a, b):
            return np.asarray(a) @ np.asarray(b).T

        def similarity_pairwise(self, a, b):
            return (np.asarray(a) * np.asarray(b)).sum(axis=1)

    for task in mteb.get_tasks(tasks=["NorQuadRetrieval", "SNLRetrieval"]):
        result = mteb.evaluate(Wrapped(), [task], cache=None)
        for done in result.task_results:
            say(model=name, benchmark=done.task_name, ndcg_at_10=round(done.get_score() * 100, 1))


def rerank(args):
    from sentence_transformers import CrossEncoder

    def load(device):
        return CrossEncoder(args.reranker, max_length=512, **how_to_load(args.reranker, device))

    reader, judge = Reader(args.model, "cuda"), load("cuda")
    pairs = []
    for name in HOMES:
        all = home(name)
        texts = [written(text) for text in all["texts"]]
        close = reader.read([q["words"] for q in all["questions"]], True) @ reader.read(texts, False).T
        order, best = [], {"right": [], "nothing": []}
        for n, question in enumerate(all["questions"]):
            may = allowed(all, question)
            some = [int(place) for place in np.argsort(-close[n]) if may[place]][:20]
            asked = [(question["words"], texts[place]) for place in some]
            pairs.extend(asked)
            points = judge.predict(asked, batch_size=20, show_progress_bar=False)
            order.append([some[place] for place in np.argsort(-points)])
            best["right" if question["find"] else "nothing"].append(float(points.max()))
        spread = {kind: [round(float(np.percentile(points, p)), 3) for p in (5, 50, 95)] for kind, points in best.items()}
        say(model=args.model, reranker=args.reranker, home=name, counts=count(all, order), best_points=spread)
    began = time.time()
    judge.predict(pairs[:400], batch_size=20, show_progress_bar=False)
    say(reranker=args.reranker, device="graphics card", ms_for_20=round((time.time() - began) * 50, 1))
    if args.slow:
        import torch

        torch.set_num_threads(4)
        judge = load("cpu")
        began = time.time()
        judge.predict(pairs[:60], batch_size=20, show_progress_bar=False)
        say(reranker=args.reranker, device="4 threads", ms_for_20=round((time.time() - began) / 3 * 1000, 1))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    kinds = parser.add_subparsers(required=True)
    one = kinds.add_parser("embed")
    one.add_argument("model")
    one.add_argument("--write", action="store_true")
    one.add_argument("--slow", action="store_true")
    one.add_argument("--norwegian", action="store_true")
    one.add_argument("--only", choices=HOMES)
    one.add_argument("--device", default="cuda", choices=("cuda", "cpu"))
    one.set_defaults(run=embed)
    two = kinds.add_parser("rerank")
    two.add_argument("model")
    two.add_argument("reranker")
    two.add_argument("--slow", action="store_true")
    two.set_defaults(run=rerank)
    args = parser.parse_args()
    args.run(args)
