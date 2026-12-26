"""Turns the three networks of DeepFilterNet3 (low latency) into the one file that hub-sound uses.

The original looks at a whole recording. This makes a network for one frame of 10 ms, which gets what it remembers as
an input and gives it back as an output. Weights are kept with 8 bits, which makes the file a quarter of the size.

    curl -LO https://raw.githubusercontent.com/Rikorose/DeepFilterNet/main/models/DeepFilterNet3_ll_onnx.tar.gz
    tar xzf DeepFilterNet3_ll_onnx.tar.gz
    pip install onnx onnxsim
    python3 make_noise_filter.py tmp/export crates/hub-extras/files/noise-cancellation/noise.onnx
"""

import sys

import numpy as np
import onnx
from onnx import TensorProto, helper, numpy_helper
from onnxsim import simplify

folder, target = sys.argv[1], sys.argv[2]
FLOAT = TensorProto.FLOAT


def whole(name):
    """The network as it is, with one frame going in and all shapes known."""
    model = onnx.load(f"{folder}/{name}.onnx")
    shapes = {i.name: [d.dim_value or 1 for d in i.type.tensor_type.shape.dim] for i in model.graph.input}
    model, fine = simplify(model, overwrite_input_shapes=shapes)
    assert fine, name
    return model.graph


nodes, weights, states = [], [], []


def remember(name, shape):
    states.append((name, shape))
    return f"{name}_in", f"{name}_out"


def take(name, given):
    """Adds a network whose inputs are called as in `given`. Everything else gets its name in front."""
    graph = whole(name)
    known = {w.name: numpy_helper.to_array(w) for w in graph.initializer}
    called = lambda it: it and given.get(it, f"{name}/{it}")
    shapes = {v.name: [d.dim_value for d in v.type.tensor_type.shape.dim] for v in [*graph.value_info, *graph.input, *graph.output]}
    for weight in graph.initializer:
        copy = TensorProto()
        copy.CopyFrom(weight)
        copy.name = called(weight.name)
        weights.append(copy)
    for node in graph.node:
        if node.op_type == "Constant":
            weights.append(numpy_helper.from_array(numpy_helper.to_array(node.attribute[0].t), called(node.output[0])))
            continue
        inputs, outputs = [called(i) for i in node.input], [called(o) for o in node.output]
        pads = next((list(a.ints) for a in node.attribute if a.name == "pads"), [])
        if node.op_type == "Conv" and pads[0]:
            # Silence from before the recording becomes the frames that came before this one.
            past = pads[0]
            assert not pads[2]
            batch, channels, _, bands = shapes[node.input[0]]
            before, after = remember(f"frames{len(states)}", [batch, channels, past, bands])
            both = f"{after}/both"
            nodes.append(helper.make_node("Concat", [before, inputs[0]], [both], axis=2))
            inputs[0] = both
            ends = [numpy_helper.from_array(np.array([v]), f"{after}/{n}") for n, v in
                    [("from", 1), ("to", 1 + past), ("axis", 2)]]
            weights.extend(ends)
            nodes.append(helper.make_node("Slice", [both, *(e.name for e in ends)], [after]))
        copy = onnx.NodeProto()
        copy.CopyFrom(node)
        if node.op_type == "GRU":
            size = next(a.i for a in node.attribute if a.name == "hidden_size")
            before, after = remember(f"mind{len(states)}", [1, 1, size])
            inputs = [*inputs[:4], "", before]
            outputs = [outputs[0], after]
        copy.name = f"{name}/{node.name}"
        del copy.input[:], copy.output[:]
        copy.input.extend(inputs)
        copy.output.extend(outputs)
        for attribute in list(copy.attribute):
            if attribute.name == "pads" and node.op_type == "Conv":
                attribute.ints[0] = 0
            if attribute.name == "axes":
                # An input since version 13 of ONNX.
                weights.append(numpy_helper.from_array(np.array(attribute.ints), f"{copy.name}/axes"))
                copy.input.append(weights[-1].name)
                copy.attribute.remove(attribute)
        nodes.append(copy)


between = {n: n for n in ["e0", "e1", "e2", "e3", "emb", "c0"]}
take("enc", {"feat_erb": "bands", "feat_spec": "spectrum", "lsnr": "clearness", **between})
take("erb_dec", {"m": "gains", **between})
take("df_dec", {"coefs": "filters", **between})

# Eight bits for each large weight, with a scale for each row.
used, small = {i for n in nodes for i in n.input}, []
for weight in weights:
    if weight.name not in used:
        continue
    value = numpy_helper.to_array(weight)
    if value.dtype != np.float32 or value.size < 4096:
        small.append(weight)
        continue
    axis = 1 if value.ndim == 3 and value.shape[0] == 1 else 0
    others = tuple(i for i in range(value.ndim) if i != axis)
    scale = np.maximum(np.abs(value).max(others) / 127, 1e-9).astype(np.float32)
    around = scale.reshape([-1 if i == axis else 1 for i in range(value.ndim)])
    whole_numbers = np.clip(np.round(value / around), -127, 127).astype(np.int8)
    zero = np.zeros(len(scale), np.int8)
    parts = [numpy_helper.from_array(v, f"{weight.name}/{n}") for n, v in
             [("whole", whole_numbers), ("scale", scale), ("zero", zero)]]
    small.extend(parts)
    nodes.insert(0, helper.make_node("DequantizeLinear", [p.name for p in parts], [weight.name], axis=axis))

made = {o for n in nodes for o in n.output}
ways_out = ["gains", "filters", "clearness"]
assert set(ways_out) <= made, "a network calls its result something else now"
graph = helper.make_graph(
    nodes, "noise filter",
    [helper.make_tensor_value_info("bands", FLOAT, [1, 1, 1, 32]),
     helper.make_tensor_value_info("spectrum", FLOAT, [1, 2, 1, 96])]
    + [helper.make_tensor_value_info(f"{n}_in", FLOAT, s) for n, s in states],
    [helper.make_tensor_value_info(n, FLOAT, None) for n in ways_out]
    + [helper.make_tensor_value_info(f"{n}_out", FLOAT, s) for n, s in states],
    small,
)
model = helper.make_model(graph, opset_imports=[helper.make_opsetid("", 13)])
model.ir_version = 8
onnx.save(model, target)
print(len(states), "things to remember,", len(nodes), "steps")
