# Intella Tandem 3D models

`build_models.py` builds the Tandem console and its controller from code in
Blender, then exports models and renders.

| File | What it is |
|---|---|
| `tandem.blend` | Blender scene with both models, studio lighting and cameras |
| `tandem_console.glb` | Console model (glTF binary, metres) |
| `tandem_controller.glb` | Controller model (glTF binary, metres) |
| `../renders/*.png` | Product renders |

## Rebuilding

Needs Python 3.13 and Blender's Python module:

```bash
python3 -m venv .venv
```

```bash
.venv/bin/pip install bpy
```

```bash
.venv/bin/python build_models.py OUT_DIR
```

Options:

- `--quick` renders small, low-sample previews.
- `--no-render` only writes the `.blend` and `.glb` files.
- `SHOTS=console_hero,controller_top` (environment variable) renders only the named shots.

Shots: `console_hero`, `console_front`, `console_rear`, `controller_hero`,
`controller_top`, `tandem_set`.
