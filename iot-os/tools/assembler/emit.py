# SPDX-License-Identifier: MPL-2.0
"""Materialize a checked plan without reading application files or selecting again."""
import json

from assembly import need, serialize
from .plan import Plan


def emit(plan, project):
    need(isinstance(plan, Plan), "validated plan required")
    data = plan.document
    folder = project / "target/profiles" / data["id"]
    folder.mkdir(parents=True, exist_ok=True)
    bindings = data["bindings"]
    if bindings is not None:
        text = json.dumps(bindings, sort_keys=True, indent=2) + "\n"
        (folder / "bindings.json").write_text(text)
        (project / "bindings.json").write_text(text)
    else:
        (project / "bindings.json").unlink(missing_ok=True)
    (folder / "system.toml").write_text(serialize(data["configuration"]))
    (folder / "plan.json").write_text(plan.payload)
    (project / "target/iot-profile.rs").write_text(plan.recipe)
    (folder / "recipe.rs").write_text(plan.recipe)
    return folder


def check_artifacts(plan, project, profile):
    need(isinstance(plan, Plan), "validated plan required")
    need(
        profile == project / "target/profiles" / plan.document["id"], "profile mismatch"
    )
    need((profile / "plan.json").read_text() == plan.payload, "plan drift")
    for path in (profile / "recipe.rs", project / "target/iot-profile.rs"):
        need(path.read_text() == plan.recipe, "recipe drift")
    data = plan.document
    if data["bindings"] is not None:
        for path in (project / "bindings.json", profile / "bindings.json"):
            need(json.loads(path.read_text()) == data["bindings"], "binding drift")
    for path in (project / "system.toml", profile / "system.toml"):
        need(
            path.read_text() == serialize(data["configuration"]), "configuration drift"
        )
    from .image import PLUGIN, ROOT
    wrapper = (ROOT / PLUGIN).read_text()

    for role, body in plan.sources:
        folder = project / "crates" / ("ext-" + role) / "src"
        library = (folder / "lib.rs").read_text()
        if role.startswith(("flow-", "mem-", "rt-")):
            need(library == body, f"staged source drift {role}")
        else:
            need(
                library == wrapper and (folder / "plugin.rs").read_text() == body,
                f"staged source drift {role}",
            )
