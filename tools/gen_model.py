"""把 BAAI/bge-small-zh-v1.5 压成 8 位整数,生成 crates/search/model/ 里的文件。

用法:python tools/gen_model.py <放着 model.safetensors 和 vocab.txt 的目录>
下载自 https://huggingface.co/BAAI/bge-small-zh-v1.5 ,版本 7999e1d3359715c523056ef9478215996d62a620。
需要 numpy。

格式:"QYEM0001",然后按固定顺序接各个张量(小端)。二维的:每行一个 f32 比例,再接 i8 数据;
一维的:f32。形状和顺序写死在 crates/search/src/embed.rs 里。
"""

import hashlib
import json
import pathlib
import struct
import sys

import numpy as np

SHA256 = "354763b9b1357bc9c44f62c6be2276321081ed2567773608c0d0785b61d5a026"
src = pathlib.Path(sys.argv[1])
out = pathlib.Path(__file__).resolve().parent.parent / "crates/search/model"

raw = (src / "model.safetensors").read_bytes()
if hashlib.sha256(raw).hexdigest() != SHA256:
    sys.exit("model.safetensors 不是预期的版本")
n = struct.unpack("<Q", raw[:8])[0]
head, data = json.loads(raw[8 : 8 + n]), raw[8 + n :]


def tensor(name):
    h = head[name]
    assert h["dtype"] == "F32", name
    a, b = h["data_offsets"]
    return np.frombuffer(data[a:b], "<f4").reshape(h["shape"])


def pack(name):
    t = tensor(name)
    if t.ndim == 1:
        return t.tobytes()
    s = np.abs(t).max(1, keepdims=True) / 127
    s[s == 0] = 1
    return s.astype("<f4").tobytes() + np.round(t / s).astype("i1").tobytes()


names = [f"embeddings.{k}_embeddings.weight" for k in ("word", "position", "token_type")]
names += ["embeddings.LayerNorm.weight", "embeddings.LayerNorm.bias"]
for i in range(4):
    for k in ("attention.self.query", "attention.self.key", "attention.self.value", "attention.output.dense",
              "attention.output.LayerNorm", "intermediate.dense", "output.dense", "output.LayerNorm"):
        names += [f"encoder.layer.{i}.{k}.weight", f"encoder.layer.{i}.{k}.bias"]

out.mkdir(parents=True, exist_ok=True)
blob = b"QYEM0001" + b"".join(pack(k) for k in names)
(out / "bge-small-zh-v1.5.i8").write_bytes(blob)
(out / "vocab.txt").write_bytes((src / "vocab.txt").read_bytes())
print(len(blob), "字节", hashlib.sha256(blob).hexdigest())
