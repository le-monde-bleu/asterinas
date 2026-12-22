# SPDX-License-Identifier: MPL-2.0
"""Add an eligible but unreachable datagram crate to a disposable workspace."""
import contextlib
import io

import extensions as sdk


def unused(app):
    folder = app / "components/spare"
    (folder / "src").mkdir(parents=True)
    (folder / "src/lib.rs").write_text(
        'compile_error!("unselected network crate compiled");\n'
    )
    (folder / "Cargo.toml").write_text(sdk.manifest("ext-spare", "../../api"))
    (folder / "component.toml").write_text(
        '[component]\nname="spare"\nkind="datagram"\nimplementation="Plugin"\n'
    )
    (app / "Cargo.toml").write_text(
        sdk.workspace({"my_app": "app", "spare": "components/spare"})
    )
    (app / "Cargo.lock").write_text(sdk.lock(["app", "spare"]))
    return '\n[components.spare]\npath="components/spare"\n'


def thread_service(app, external):
    """Same app, same workspace, different service selection."""
    with contextlib.redirect_stdout(io.StringIO()):
        sdk.template(app, "thread")
    path = app / "components/double"
    (path / "src").mkdir(parents=True)
    (path / "src/lib.rs").write_text((sdk.SDK / "service.rs").read_text())
    (path / "Cargo.toml").write_text(sdk.manifest("ext-double", "../../api"))
    (path / "component.toml").write_text(
        '[component]\nname="double"\nkind="service"\nimplementation="Plugin"\n'
    )
    (app / "Cargo.toml").write_text(
        sdk.workspace({"my_app": "app", "double": "components/double"})
    )
    (app / "Cargo.lock").write_text(sdk.lock(["app", "double"]))
    (app / "app/src/lib.rs").write_text((sdk.ROOT / "tests/fixtures/m3_thread.rs").read_text())
    (app / "app.toml").write_text(
        """[app]
package="my_app"
entry="Plugin"
model="thread"
requires=["service.call@1","output.publish@1"]
state_bytes=0
"""
    )
    config = """[system]
version=2
name="service-example"
platform = "riscv64"
[application]
manifest="app.toml"
[permissions]
allow=["service.call","output.publish","sensor.read","task.spawn"]
[components.my_app]
path="app"
[components.double]
path="components/double"
[bindings]
"""
    (app / "product.toml").write_text(
        config
        + '"service.call@1" = "'
        + ("client.double" if external else "standard")
        + '"\n'
    )
    (app / "vectors.json").write_text(
        '{"expected":[10,14]}' if external else '{"expected":[5,7]}'
    )
