# SPDX-License-Identifier: MPL-2.0
"""Project the R1 catalog into provider domains without loading deployment code."""
import re
import tomllib
from assembly import ROOT, need


def read(path):
    return tomllib.loads((ROOT / "catalog" / path).read_text(encoding="utf8"))


schema = read("roles/modules.toml")
roles = schema["roles"]
defaults = read("profiles/default.toml")["defaults"]
flow = read("roles/flow.toml")
need(
    schema["version"] == 1
    and set(defaults) == {k for k, v in roles.items() if v["domain"] != "mem"},
    "invalid module defaults",
)
need(set(flow) == {k for k, v in roles.items() if v["domain"] == "flow"}, "flow roles")
runtime_defaults = {
    k: v[3:] for k, v in defaults.items() if v.startswith("rt.") and k != "ready_queue"
}
flow_options = {}
for role, spec in flow.items():
    default = defaults[role].removeprefix("flow.")
    names = spec["implementations"]
    need(
        default in names and len(names) == len(set(names)),
        f"invalid flow defaults {role}",
    )
    flow_options[role] = (default, *(name for name in names if name != default))

# Build only the public name map. Reviewed packages are always read and
# authenticated from the deployment's own directory for this request.
need(
    all(
        schema["domains"][key]["review"] is (key != "flow")
        for key in ("rt", "mem", "flow")
    ),
    "review scope",
)
need(
    all(
        value.startswith(roles[key]["domain"] + ".") for key, value in defaults.items()
    ),
    "default domain mismatch",
)
implementations = {}
for role, names in flow_options.items():
    for name in names:
        need(re.fullmatch("[a-z][a-z0-9_]{0,23}", name), "invalid flow name")
        key = "flow." + name
        need(key not in implementations, "duplicate " + key)
        implementations[key] = {"role": role, "metadata": {}}
selection_index = dict(roles=roles, defaults=defaults, implementations=implementations)
