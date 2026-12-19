# /// script
# requires-python = ">=3.10"
# dependencies = ["onnxruntime==1.31.0", "tokenizers==0.23.2", "numpy"]
# ///
import argparse
import hashlib
import json
from pathlib import Path

import numpy as np
import onnxruntime as ort
from tokenizers import Tokenizer

FIXTURE = Path(__file__).resolve().parent.parent / "tests/fixtures/embedding_reference.json"
MODEL = {
    "repo": "Xenova/multilingual-e5-small",
    "revision": "761b726dd34fb83930e26aab4e9ac3899aa1fa78",
    "file": "onnx/model_quantized.onnx",
    "sha256": "f80102d3f2a1229f387d3c81909990d8945513e347b0eab049f7de3c6f98c193",
}
PREFIX = {"query": "query: ", "passage": "passage: "}
MAX_TOKENS = 512


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--model-dir", type=Path, required=True)
    parser.add_argument("--out", type=Path, default=FIXTURE)
    args = parser.parse_args()

    model_path = args.model_dir / "model.onnx"
    digest = hashlib.sha256(model_path.read_bytes()).hexdigest()
    if digest != MODEL["sha256"]:
        raise SystemExit(f"model sha256 mismatch: {digest}")

    tokenizer = Tokenizer.from_file(str(args.model_dir / "tokenizer.json"))
    tokenizer.no_padding()
    tokenizer.enable_truncation(MAX_TOKENS)
    session = ort.InferenceSession(str(model_path), providers=["CPUExecutionProvider"])
    wants_type_ids = any(i.name == "token_type_ids" for i in session.get_inputs())

    def embed(kind: str, text: str) -> list[float]:
        ids = tokenizer.encode(PREFIX[kind] + text).ids
        feed = {
            "input_ids": np.array([ids], dtype=np.int64),
            "attention_mask": np.ones((1, len(ids)), dtype=np.int64),
        }
        if wants_type_ids:
            feed["token_type_ids"] = np.zeros((1, len(ids)), dtype=np.int64)
        hidden = session.run(None, feed)[0][0]
        pooled = hidden.mean(axis=0)
        pooled /= np.linalg.norm(pooled)
        return [round(float(x), 6) for x in pooled]

    cases = json.loads(FIXTURE.read_text(encoding="utf-8"))["cases"]
    out = ["{", f' "model": {json.dumps(MODEL)},', f' "onnxruntime": {json.dumps(ort.__version__)},', ' "cases": [']
    rows = []
    for case in cases:
        vector = embed(case["kind"], case["text"])
        rows.append(
            "  {"
            f'"kind": {json.dumps(case["kind"])}, '
            f'"text": {json.dumps(case["text"], ensure_ascii=False)}, '
            f'"vector": {json.dumps(vector)}'
            "}"
        )
    out.append(",\n".join(rows))
    out += [" ]", "}", ""]
    args.out.write_text("\n".join(out), encoding="utf-8")


if __name__ == "__main__":
    main()
