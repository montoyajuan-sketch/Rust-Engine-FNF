"""
FlxAnimate Texture Atlas Viewer
Independent Python previewer for Adobe Animate / HaxeFlixel FlxAnimate exports.

Required: Python 3.10+ and Pillow
Run: py tools/flxanimate_viewer.py
"""

from __future__ import annotations

import json
import math
import time
import traceback
from pathlib import Path
import tkinter as tk
from tkinter import ttk, filedialog, messagebox

try:
    from PIL import Image, ImageDraw, ImageTk
except ImportError:
    _root = tk.Tk()
    _root.withdraw()
    messagebox.showerror(
        "Falta Pillow",
        "Este visor necesita Pillow.\n\nInstálalo con:\npy -m pip install pillow",
    )
    raise SystemExit(1)


APP_TITLE = "FlxAnimate Viewer"
DEFAULT_FOLDER = Path(
    r"D:\claude-chatgpt\RustEngine-FNF\assets\images\resultScreen\results-bf\resultsEXCELLENT"
)
BACKGROUND_A = (39, 41, 49, 255)
BACKGROUND_B = (49, 51, 60, 255)
MAX_RECURSION = 24


def read_json(path: Path):
    with path.open("r", encoding="utf-8-sig") as file:
        return json.load(file)


def as_list(value):
    if value is None:
        return []
    return value if isinstance(value, list) else [value]


def as_float(value, default=0.0):
    try:
        value = float(value)
        return value if math.isfinite(value) else default
    except (TypeError, ValueError):
        return default


def as_int(value, default=0):
    try:
        return int(value)
    except (TypeError, ValueError, OverflowError):
        return default


def get_field(data, *names, default=None):
    if not isinstance(data, dict):
        return default
    for name in names:
        if name in data:
            return data[name]
    return default


def compose_matrix(parent, local):
    """Affine composition using Haxe/OpenFL order: x'=a*x+c*y+tx."""
    pa, pb, pc, pd, ptx, pty = parent
    la, lb, lc, ld, ltx, lty = local
    return (
        pa * la + pc * lb,
        pb * la + pd * lb,
        pa * lc + pc * ld,
        pb * lc + pd * ld,
        pa * ltx + pc * lty + ptx,
        pb * ltx + pd * lty + pty,
    )


def matrix_from_instance(instance):
    """
    FlxElement.fromJSON maps M3D to [0, 1, 4, 5, 12, 13].
    BetterTA's MX stores the same six 2D values in compact form.
    """
    if not isinstance(instance, dict):
        return (1.0, 0.0, 0.0, 1.0, 0.0, 0.0)

    mx = instance.get("MX")
    m3d = instance.get("M3D")

    if isinstance(mx, list) and len(mx) >= 6:
        values = [as_float(v) for v in mx[:6]]
        result = tuple(values)
    elif isinstance(m3d, list) and len(m3d) >= 14:
        result = (
            as_float(m3d[0], 1.0),
            as_float(m3d[1]),
            as_float(m3d[4]),
            as_float(m3d[5], 1.0),
            as_float(m3d[12]),
            as_float(m3d[13]),
        )
    elif isinstance(m3d, dict):
        result = (
            as_float(get_field(m3d, "m00", default=1.0), 1.0),
            as_float(get_field(m3d, "m01")),
            as_float(get_field(m3d, "m10")),
            as_float(get_field(m3d, "m11", default=1.0), 1.0),
            as_float(get_field(m3d, "m30")),
            as_float(get_field(m3d, "m31")),
        )
    else:
        result = (1.0, 0.0, 0.0, 1.0, 0.0, 0.0)

    # FlxElement.fromJSON adds POS to the matrix translation.
    bitmap = instance.get("bitmap")
    pos = get_field(bitmap, "POS", default=None)
    if pos is None:
        pos = instance.get("POS")
    if isinstance(pos, dict):
        result = (
            result[0], result[1], result[2], result[3],
            result[4] + as_float(pos.get("x")),
            result[5] + as_float(pos.get("y")),
        )
    return result


def alpha_from_color(color_data):
    """Read the common Adobe Animate alpha multiplier (C.M == 'CA')."""
    if not isinstance(color_data, dict):
        return 1.0
    mode = str(color_data.get("M", "")).upper()
    alpha = color_data.get("AM")
    if alpha is None and mode in ("ALPHA", "A"):
        alpha = color_data.get("A")
    if alpha is None:
        return 1.0
    return max(0.0, min(1.0, as_float(alpha, 1.0)))


def safe_name(value):
    return str(value) if value is not None else ""


class FlxAnimateDocument:
    def __init__(self):
        self.folder = None
        self.animation = {}
        self.atlases = []
        self.sprites = {}
        self.symbols = {}
        self.root_name = ""
        self.stage_instance = None
        self.framerate = 24.0
        self.warnings = []
        self.layer_visibility = {}
        self._crop_cache = {}

    def load(self, folder):
        folder = Path(folder).expanduser().resolve()
        if not folder.is_dir():
            raise ValueError(f"No existe la carpeta:\n{folder}")

        animation_path = folder / "Animation.json"
        if not animation_path.is_file():
            raise ValueError(
                "No encontré Animation.json en la carpeta seleccionada.\n"
                "Selecciona la carpeta del atlas, no el archivo JSON."
            )

        animation = read_json(animation_path)
        an = get_field(animation, "AN", "ANIMATION", default={}) or {}
        md = get_field(animation, "MD", "metadata", default={}) or {}
        sd = get_field(animation, "SD", "SYMBOL_DICTIONARY", default={}) or {}

        if not isinstance(an, dict) or not get_field(an, "TL", "TIMELINE"):
            raise ValueError("Animation.json no contiene AN.TL / la línea de tiempo principal.")

        self.folder = folder
        self.animation = animation
        metadata_path = folder / "metadata.json"
        if metadata_path.is_file():
            try:
                external_metadata = read_json(metadata_path)
                if isinstance(external_metadata, dict):
                    md = {**md, **external_metadata}
            except Exception as exc:
                self.warnings.append(f"No se pudo leer metadata.json: {exc}")

        self.framerate = max(1.0, min(240.0, as_float(get_field(md, "FRT", "framerate"), 24.0)))
        self.symbols = {}
        self.sprites = {}
        self.atlases = []
        self.warnings = []
        self.layer_visibility = {}
        self._crop_cache = {}

        root_name = safe_name(get_field(an, "SN", "SYMBOL_name", default="Main"))
        root_timeline = get_field(an, "TL", "TIMELINE", default={})
        self.symbols[root_name] = root_timeline

        symbol_entries = get_field(sd, "S", "Symbols", default=[]) or []
        for symbol in as_list(symbol_entries):
            if not isinstance(symbol, dict):
                continue
            name = safe_name(get_field(symbol, "SN", "SYMBOL_name"))
            timeline = get_field(symbol, "TL", "TIMELINE")
            if name and timeline:
                if name in self.symbols:
                    self.warnings.append(f"Símbolo duplicado: {name}")
                else:
                    self.symbols[name] = timeline

        # Better Texture Atlas exports can keep symbol timelines in LIBRARY/*.json.
        library_dir = folder / "LIBRARY"
        if library_dir.is_dir():
            for library_file in sorted(library_dir.rglob("*.json")):
                try:
                    library_data = read_json(library_file)
                    relative_name = library_file.relative_to(library_dir).with_suffix("")
                    name = relative_name.as_posix()
                    timeline = get_field(library_data, "TL", "TIMELINE", default=library_data)
                    if isinstance(timeline, dict) and get_field(timeline, "L", "LAYERS") is not None:
                        self.symbols.setdefault(name, timeline)
                except Exception as exc:
                    self.warnings.append(f"No se pudo leer {library_file.name}: {exc}")

        stage = get_field(an, "STI", "StageInstance", default={}) or {}
        self.stage_instance = get_field(stage, "SI", "SYMBOL_Instance")
        if isinstance(self.stage_instance, dict):
            self.root_name = safe_name(self.stage_instance.get("SN")) or root_name
        else:
            self.root_name = root_name

        if self.root_name not in self.symbols:
            self.warnings.append(
                f"El símbolo inicial '{self.root_name}' no aparece en SD; "
                f"se usará '{root_name}'."
            )
            self.root_name = root_name

        map_paths = self._find_spritemaps(folder)
        if not map_paths:
            raise ValueError("No encontré spritemap.json ni spritemap1.json en la carpeta.")

        for map_path in map_paths:
            self._load_spritemap(map_path)

        if not self.sprites:
            raise ValueError("No se pudo cargar ningún sprite desde los spritemaps.")

        self._scan_advanced_features()
        return self

    def _scan_advanced_features(self):
        found = set()
        for symbol_name, timeline in self.symbols.items():
            for layer in self.layers_for(timeline):
                layer_name = safe_name(get_field(layer, "LN", "Layer_name", default="layer"))
                if get_field(layer, "LT", "Layer_type") is not None or get_field(layer, "Clpb", "Clipped_by") is not None:
                    found.add("capas máscara/recorte (LT / Clpb)")
                for frame in self.frames_for(layer):
                    if get_field(frame, "F", "filters"):
                        found.add("filtros de fotograma")
                    color = get_field(frame, "C", "color")
                    if isinstance(color, dict):
                        mode = str(color.get("M", "")).upper()
                        if mode and mode not in ("CA", "ALPHA", "A"):
                            found.add("efectos de color distintos de alpha")
                    for element in as_list(get_field(frame, "E", "elements", default=[])):
                        if not isinstance(element, dict):
                            continue
                        instance = element.get("SI") or element.get("ASI") or {}
                        if not isinstance(instance, dict):
                            continue
                        if get_field(instance, "F", "filters"):
                            found.add("filtros de símbolo")
                        blend = str(get_field(instance, "B", "blendMode", default="")).upper()
                        if blend and blend not in ("NORMAL", "0"):
                            found.add("modos de mezcla")
        for feature in sorted(found):
            self.warnings.append(f"Este visor no replica todavía: {feature}.")

    @staticmethod
    def _find_spritemaps(folder):
        paths = list(folder.glob("spritemap*.json"))

        def sort_key(path):
            stem = path.stem.lower()
            suffix = stem.replace("spritemap", "")
            return (0 if suffix == "" else 1, as_int(suffix, 0), stem)

        return sorted(paths, key=sort_key)

    def _load_spritemap(self, json_path):
        data = read_json(json_path)
        atlas = get_field(data, "ATLAS", default={}) or {}
        metadata = get_field(data, "meta", "META", default={}) or {}
        image_name = safe_name(get_field(metadata, "image", default=""))
        image_path = json_path.parent / image_name if image_name else json_path.with_suffix(".png")

        if not image_path.is_file():
            # Common naming fallback if metadata is missing or uses a stale name.
            candidates = [
                json_path.with_suffix(".png"),
                json_path.parent / (json_path.stem + ".png"),
            ]
            image_path = next((p for p in candidates if p.is_file()), None)

        if image_path is None or not image_path.is_file():
            self.warnings.append(f"No se encontró la imagen del atlas para {json_path.name}.")
            return

        atlas_image = Image.open(image_path).convert("RGBA")
        self.atlases.append(atlas_image)

        sprite_entries = get_field(atlas, "SPRITES", default=[]) or []
        loaded = 0
        for entry in as_list(sprite_entries):
            sprite = get_field(entry, "SPRITE", default=entry)
            if not isinstance(sprite, dict):
                continue
            name = safe_name(sprite.get("name"))
            if not name:
                continue
            x = as_int(sprite.get("x"))
            y = as_int(sprite.get("y"))
            w = as_int(sprite.get("w"))
            h = as_int(sprite.get("h"))
            if w <= 0 or h <= 0:
                continue
            if x < 0 or y < 0 or x + w > atlas_image.width or y + h > atlas_image.height:
                self.warnings.append(f"Rectángulo fuera del atlas: {name} ({json_path.name})")
                continue
            self.sprites[name] = {
                "atlas": atlas_image,
                "box": (x, y, x + w, y + h),
                "rotated": bool(sprite.get("rotated", False)),
            }
            loaded += 1

        if loaded == 0:
            self.warnings.append(f"{json_path.name} no contiene sprites válidos.")

    def sprite_image(self, name):
        if name in self._crop_cache:
            return self._crop_cache[name]
        info = self.sprites.get(name)
        if not info:
            return None
        image = info["atlas"].crop(info["box"])
        if info["rotated"]:
            # FlxAnimate stores rotated atlas frames with ANGLE_NEG_90.
            image = image.transpose(Image.Transpose.ROTATE_90)
        self._crop_cache[name] = image
        return image

    def timeline_for(self, symbol_name):
        return self.symbols.get(symbol_name)

    @staticmethod
    def layers_for(timeline):
        return as_list(get_field(timeline, "L", "LAYERS", default=[]))

    @staticmethod
    def frames_for(layer):
        frames = as_list(get_field(layer, "FR", "Frames", default=[]))
        return sorted(
            [f for f in frames if isinstance(f, dict)],
            key=lambda f: as_int(get_field(f, "I", "index")),
        )

    def frame_count(self, symbol_name):
        timeline = self.timeline_for(symbol_name)
        if not timeline:
            return 1
        end = 1
        for layer in self.layers_for(timeline):
            for frame in self.frames_for(layer):
                start = as_int(get_field(frame, "I", "index"))
                duration = max(1, as_int(get_field(frame, "DU", "duration"), 1))
                end = max(end, start + duration)
        return max(1, end)

    def keyframe_at(self, layer, frame_index):
        for keyframe in self.frames_for(layer):
            start = as_int(get_field(keyframe, "I", "index"))
            duration = max(1, as_int(get_field(keyframe, "DU", "duration"), 1))
            if start <= frame_index < start + duration:
                return keyframe
        return None

    def labels_at(self, symbol_name, frame_index):
        labels = []
        timeline = self.timeline_for(symbol_name)
        if not timeline:
            return labels
        for layer in self.layers_for(timeline):
            keyframe = self.keyframe_at(layer, frame_index)
            label = safe_name(get_field(keyframe, "N", "name")) if keyframe else ""
            if label and label not in labels:
                labels.append(label)
        return labels

    def layer_names(self, symbol_name):
        timeline = self.timeline_for(symbol_name)
        return [
            safe_name(get_field(layer, "LN", "Layer_name", default=f"Layer {i + 1}"))
            for i, layer in enumerate(self.layers_for(timeline))
        ]


class FlxAnimateRenderer:
    def __init__(self, document):
        self.doc = document

    def _instance_frame(self, instance, local_frame, symbol_length):
        first = max(0, as_int(instance.get("FF"), 0))
        loop_code = str(instance.get("LP", "LP")).upper()
        reverse = loop_code.endswith("R")
        if reverse:
            loop_code = loop_code[:-1]

        symbol_type = str(instance.get("ST", "G")).upper()
        single = loop_code in ("SF", "SINGLEFRAME", "SINGLE_FRAME")
        play_once = loop_code in ("PO", "PLAYONCE", "PLAY_ONCE")

        if single or symbol_length <= 1:
            index = first
        else:
            # Graphic symbols follow the parent keyframe. MovieClips are also
            # advanced from the viewer clock here (a practical preview approximation).
            index = first + max(0, local_frame)
            if play_once:
                index = min(max(index, 0), symbol_length - 1)
            else:
                index %= symbol_length

        if reverse and symbol_length > 0:
            index = (symbol_length - 1) - (index % symbol_length)
        return index

    def _collect_symbol(self, symbol_name, frame_index, parent_matrix, parent_alpha,
                        commands, stack, depth, forced_hidden=None):
        if depth > MAX_RECURSION or symbol_name in stack:
            return
        timeline = self.doc.timeline_for(symbol_name)
        if not timeline:
            return

        layers = self.doc.layers_for(timeline)
        next_stack = stack + (symbol_name,)

        # FlxAnimate traverses the stored layer list in reverse when drawing.
        for layer_index in range(len(layers) - 1, -1, -1):
            layer = layers[layer_index]
            layer_name = safe_name(get_field(layer, "LN", "Layer_name", default=f"Layer {layer_index + 1}"))
            visibility_key = (symbol_name, layer_name)
            if self.doc.layer_visibility.get(visibility_key, True) is False:
                continue
            if get_field(layer, "visible", "V", default=True) is False:
                continue

            keyframe = self.doc.keyframe_at(layer, frame_index)
            if not keyframe:
                continue

            key_start = as_int(get_field(keyframe, "I", "index"))
            local_frame = max(0, frame_index - key_start)
            frame_alpha = parent_alpha * alpha_from_color(get_field(keyframe, "C", "color"))
            elements = as_list(get_field(keyframe, "E", "elements", default=[]))

            for element in elements:
                self._collect_element(
                    element, local_frame, parent_matrix, frame_alpha,
                    commands, next_stack, depth + 1
                )

    def _collect_element(self, element, local_frame, parent_matrix, parent_alpha,
                         commands, stack, depth):
        if not isinstance(element, dict) or depth > MAX_RECURSION:
            return

        instance = element.get("SI")
        is_symbol = isinstance(instance, dict)
        if not is_symbol:
            instance = element.get("ASI")
        if not isinstance(instance, dict):
            return
        if get_field(instance, "V", "visible", default=True) is False:
            return

        local_matrix = matrix_from_instance(instance)
        matrix = compose_matrix(parent_matrix, local_matrix)
        alpha = parent_alpha * alpha_from_color(get_field(instance, "C", "color"))

        if is_symbol:
            bitmap_data = instance.get("bitmap")
            bitmap_name = safe_name(get_field(bitmap_data, "N", "name", default=""))
            if bitmap_name:
                self._add_sprite(bitmap_name, matrix, alpha, commands)
                return

            child_name = safe_name(get_field(instance, "SN", "SYMBOL_name", default=""))
            if child_name in self.doc.symbols:
                child_length = self.doc.frame_count(child_name)
                child_frame = self._instance_frame(instance, local_frame, child_length)
                self._collect_symbol(
                    child_name, child_frame, matrix, alpha,
                    commands, stack, depth + 1
                )
                return

            # Some exporter variants keep only the raster fallback in bitmap.
            if isinstance(bitmap_data, str):
                self._add_sprite(bitmap_data, matrix, alpha, commands)
            return

        sprite_name = safe_name(get_field(instance, "N", "name", default=""))
        if sprite_name:
            self._add_sprite(sprite_name, matrix, alpha, commands)

    def _add_sprite(self, sprite_name, matrix, alpha, commands):
        if alpha <= 0:
            return
        image = self.doc.sprite_image(sprite_name)
        if image is None:
            return
        commands.append((image, matrix, max(0.0, min(1.0, alpha))))

    @staticmethod
    def _corners(matrix, width, height):
        a, b, c, d, tx, ty = matrix
        return (
            (tx, ty),
            (a * width + tx, b * width + ty),
            (c * height + tx, d * height + ty),
            (a * width + c * height + tx, b * width + d * height + ty),
        )

    @staticmethod
    def _checker(width, height):
        canvas = Image.new("RGBA", (width, height), BACKGROUND_A)
        draw = ImageDraw.Draw(canvas)
        tile = 18
        for y in range(0, height, tile):
            for x in range(0, width, tile):
                if ((x // tile) + (y // tile)) % 2:
                    draw.rectangle(
                        (x, y, min(width, x + tile), min(height, y + tile)),
                        fill=BACKGROUND_B,
                    )
        return canvas

    def render(self, symbol_name, frame_index, width, height, zoom=1.0):
        width = max(120, int(width))
        height = max(120, int(height))
        background = self._checker(width, height)
        commands = []

        if symbol_name == self.doc.root_name and isinstance(self.doc.stage_instance, dict):
            stage = self.doc.stage_instance
            root_matrix = matrix_from_instance(stage)
            root_alpha = alpha_from_color(get_field(stage, "C", "color"))
            stage_frame = self._instance_frame(
                stage, frame_index, self.doc.frame_count(symbol_name)
            )
        else:
            root_matrix = (1.0, 0.0, 0.0, 1.0, 0.0, 0.0)
            root_alpha = 1.0
            stage_frame = frame_index

        self._collect_symbol(
            symbol_name, stage_frame, root_matrix, root_alpha,
            commands, tuple(), 0
        )

        if not commands:
            return background, 0

        points = []
        for image, matrix, alpha in commands:
            points.extend(self._corners(matrix, image.width, image.height))

        min_x = min(point[0] for point in points)
        min_y = min(point[1] for point in points)
        max_x = max(point[0] for point in points)
        max_y = max(point[1] for point in points)
        content_w = max(1.0, max_x - min_x)
        content_h = max(1.0, max_y - min_y)

        margin = 32
        fit = min((width - margin * 2) / content_w, (height - margin * 2) / content_h)
        scale = max(0.02, min(12.0, fit * max(0.1, min(5.0, zoom))))
        offset_x = (width - content_w * scale) * 0.5 - min_x * scale
        offset_y = (height - content_h * scale) * 0.5 - min_y * scale

        for image, matrix, alpha in commands:
            a, b, c, d, tx, ty = matrix
            a *= scale
            b *= scale
            c *= scale
            d *= scale
            tx = tx * scale + offset_x
            ty = ty * scale + offset_y

            determinant = a * d - b * c
            if abs(determinant) < 1e-10:
                continue

            # Pillow's AFFINE transform maps output coordinates back into the source.
            ia = d / determinant
            ic = -c / determinant
            ib = -b / determinant
            id_ = a / determinant
            itx = -(ia * tx + ic * ty)
            ity = -(ib * tx + id_ * ty)

            transformed = image.transform(
                (width, height),
                Image.Transform.AFFINE,
                (ia, ic, itx, ib, id_, ity),
                resample=Image.Resampling.BICUBIC,
            )
            if alpha < 0.999:
                alpha_channel = transformed.getchannel("A").point(
                    lambda value, factor=alpha: int(round(value * factor))
                )
                transformed.putalpha(alpha_channel)
            background.alpha_composite(transformed)

        return background, len(commands)


class FlxAnimateViewer(tk.Tk):
    def __init__(self):
        super().__init__()
        self.title(APP_TITLE)
        self.geometry("1240x790")
        self.minsize(860, 560)

        self.document = None
        self.renderer = None
        self.current_symbol = ""
        self.current_frame = 0
        self.playing = False
        self.play_clock = time.perf_counter()
        self.frame_accumulator = 0.0
        self.speed = tk.StringVar(value="1x")
        self.zoom = tk.DoubleVar(value=1.0)
        self.zoom_label_var = tk.StringVar(value="Ajustar")
        self.symbol_var = tk.StringVar()
        self.status_var = tk.StringVar(value="Abre una carpeta que contenga Animation.json y spritemap.")
        self.frame_var = tk.StringVar(value="—")
        self.info_var = tk.StringVar(value="")
        self.photo = None
        self.last_render = None
        self._resize_job = None
        self._build_ui()

        self.bind("<space>", lambda _event: self.toggle_play())
        self.bind("<Left>", lambda _event: self.step_frame(-1))
        self.bind("<Right>", lambda _event: self.step_frame(1))
        self.bind("<Home>", lambda _event: self.seek(0))
        self.bind("<End>", lambda _event: self.seek(self.frame_max))
        self.bind("<Configure>", self._on_window_configure)
        self.after(16, self._tick)

        if DEFAULT_FOLDER.is_dir():
            self.after(120, lambda: self.load_folder(DEFAULT_FOLDER))

    def _build_ui(self):
        style = ttk.Style(self)
        try:
            style.theme_use("clam")
        except tk.TclError:
            pass
        style.configure("Title.TLabel", font=("Segoe UI", 12, "bold"))
        style.configure("Muted.TLabel", foreground="#777777")

        toolbar = ttk.Frame(self, padding=(10, 8))
        toolbar.pack(side=tk.TOP, fill=tk.X)

        ttk.Button(toolbar, text="📂 Abrir carpeta", command=self.choose_folder).pack(side=tk.LEFT)
        ttk.Button(toolbar, text="▶ / ⏸", command=self.toggle_play).pack(side=tk.LEFT, padx=(8, 3))
        ttk.Button(toolbar, text="⏮", width=4, command=lambda: self.seek(0)).pack(side=tk.LEFT, padx=2)
        ttk.Button(toolbar, text="◀", width=4, command=lambda: self.step_frame(-1)).pack(side=tk.LEFT, padx=2)
        ttk.Button(toolbar, text="▶", width=4, command=lambda: self.step_frame(1)).pack(side=tk.LEFT, padx=2)
        ttk.Button(toolbar, text="⏭", width=4, command=lambda: self.seek(self.frame_max)).pack(side=tk.LEFT, padx=2)

        ttk.Label(toolbar, text="Velocidad").pack(side=tk.LEFT, padx=(16, 4))
        speed_box = ttk.Combobox(
            toolbar, textvariable=self.speed, values=("0.25x", "0.5x", "1x", "1.5x", "2x", "4x"),
            width=7, state="readonly"
        )
        speed_box.pack(side=tk.LEFT)

        ttk.Label(toolbar, text="Zoom").pack(side=tk.LEFT, padx=(14, 4))
        zoom_box = ttk.Combobox(
            toolbar, textvariable=self.zoom_label_var,
            values=("Ajustar", "75%", "100%", "125%", "150%", "200%"),
            width=8, state="readonly"
        )
        zoom_box.pack(side=tk.LEFT)
        zoom_box.bind("<<ComboboxSelected>>", self._zoom_changed)

        ttk.Button(toolbar, text="Guardar PNG", command=self.export_frame).pack(side=tk.RIGHT)

        self.path_label = ttk.Label(self, text="Ningún atlas cargado", style="Muted.TLabel", padding=(12, 0, 12, 8))
        self.path_label.pack(side=tk.TOP, fill=tk.X)

        body = ttk.Panedwindow(self, orient=tk.HORIZONTAL)
        body.pack(fill=tk.BOTH, expand=True, padx=10, pady=(0, 8))

        sidebar = ttk.Frame(body, padding=8, width=245)
        body.add(sidebar, weight=0)

        ttk.Label(sidebar, text="Símbolo / animación", style="Title.TLabel").pack(anchor="w")
        self.symbol_box = ttk.Combobox(sidebar, textvariable=self.symbol_var, state="readonly")
        self.symbol_box.pack(fill=tk.X, pady=(6, 12))
        self.symbol_box.bind("<<ComboboxSelected>>", self._symbol_changed)

        ttk.Label(sidebar, text="Capas", style="Title.TLabel").pack(anchor="w")
        self.layers_frame = ttk.Frame(sidebar)
        self.layers_frame.pack(fill=tk.BOTH, expand=True, pady=(6, 8))

        ttk.Separator(sidebar).pack(fill=tk.X, pady=8)
        ttk.Label(sidebar, textvariable=self.info_var, justify=tk.LEFT, wraplength=220).pack(anchor="w")
        ttk.Label(
            sidebar,
            text="Teclas: Espacio = reproducir/pausar · ←/→ = fotograma · Inicio/Fin",
            wraplength=220,
            justify=tk.LEFT,
            style="Muted.TLabel",
        ).pack(anchor="w", pady=(12, 0))

        preview_frame = ttk.Frame(body)
        body.add(preview_frame, weight=1)
        self.canvas = tk.Canvas(preview_frame, background="#272932", highlightthickness=0)
        self.canvas.pack(fill=tk.BOTH, expand=True)
        self.canvas.bind("<Configure>", self._on_canvas_resize)
        self.canvas.bind("<MouseWheel>", self._mouse_zoom)
        self.canvas.bind("<Button-4>", lambda _e: self._change_zoom(1.1))
        self.canvas.bind("<Button-5>", lambda _e: self._change_zoom(1 / 1.1))

        timeline_bar = ttk.Frame(self, padding=(10, 4, 10, 10))
        timeline_bar.pack(side=tk.BOTTOM, fill=tk.X)
        ttk.Label(timeline_bar, textvariable=self.frame_var, width=20).pack(side=tk.LEFT)
        self.timeline_scale = ttk.Scale(
            timeline_bar, from_=0, to=0, orient=tk.HORIZONTAL, command=self._timeline_changed
        )
        self.timeline_scale.pack(side=tk.LEFT, fill=tk.X, expand=True, padx=8)
        self.status_label = ttk.Label(self, textvariable=self.status_var, anchor="w", padding=(12, 4))
        self.status_label.pack(side=tk.BOTTOM, fill=tk.X)

    @property
    def frame_max(self):
        if not self.document or not self.current_symbol:
            return 0
        return max(0, self.document.frame_count(self.current_symbol) - 1)

    def choose_folder(self):
        folder = filedialog.askdirectory(title="Selecciona la carpeta del atlas FlxAnimate")
        if folder:
            self.load_folder(Path(folder))

    def load_folder(self, folder):
        self.pause()
        self.status_var.set(f"Cargando: {folder}")
        self.update_idletasks()
        try:
            doc = FlxAnimateDocument().load(folder)
            self.document = doc
            self.renderer = FlxAnimateRenderer(doc)
            self.current_symbol = doc.root_name
            self.current_frame = 0
            self.zoom.set(1.0)

            names = list(doc.symbols.keys())
            self.symbol_box.configure(values=names)
            self.symbol_var.set(self.current_symbol)
            self.path_label.configure(text=str(doc.folder))
            self.timeline_scale.configure(from_=0, to=self.frame_max)
            self.timeline_scale.set(0)
            self._build_layer_controls()
            self._update_info()
            self.render_now()

            sprite_count = len(doc.sprites)
            atlas_count = len(doc.atlases)
            warning_count = len(doc.warnings)
            text = (
                f"Listo: {len(names)} símbolos · {sprite_count} sprites · "
                f"{atlas_count} atlas · {doc.framerate:g} FPS"
            )
            if warning_count:
                text += f" · {warning_count} aviso(s)"
            self.status_var.set(text)
            if warning_count:
                messagebox.showwarning(
                    "Atlas cargado con avisos",
                    "\n".join(doc.warnings[:18]) +
                    ("\n…" if warning_count > 18 else "")
                )
        except Exception as exc:
            self.status_var.set("No se pudo abrir el atlas.")
            messagebox.showerror("Error al cargar FlxAnimate", f"{exc}\n\n{traceback.format_exc()}")

    def _build_layer_controls(self):
        for child in self.layers_frame.winfo_children():
            child.destroy()
        if not self.document:
            return
        names = self.document.layer_names(self.current_symbol)
        if not names:
            ttk.Label(self.layers_frame, text="Este símbolo no tiene capas.").pack(anchor="w")
            return
        for name in names:
            key = (self.current_symbol, name)
            variable = tk.BooleanVar(value=self.document.layer_visibility.get(key, True))

            def changed(k=key, v=variable):
                self.document.layer_visibility[k] = v.get()
                self.render_now()

            ttk.Checkbutton(
                self.layers_frame, text=name, variable=variable, command=changed
            ).pack(anchor="w", fill=tk.X)

    def _symbol_changed(self, _event=None):
        if not self.document:
            return
        name = self.symbol_var.get()
        if name not in self.document.symbols:
            return
        self.current_symbol = name
        self.current_frame = 0
        self.pause()
        self.timeline_scale.configure(from_=0, to=self.frame_max)
        self.timeline_scale.set(0)
        self._build_layer_controls()
        self._update_info()
        self.render_now()

    def _timeline_changed(self, value):
        if not self.document:
            return
        frame = int(round(float(value)))
        if frame != self.current_frame:
            self.current_frame = max(0, min(self.frame_max, frame))
            self._update_info()
            self.render_now()

    def seek(self, frame):
        if not self.document:
            return
        self.current_frame = max(0, min(self.frame_max, int(frame)))
        self.timeline_scale.set(self.current_frame)
        self._update_info()
        self.render_now()

    def step_frame(self, amount):
        self.pause()
        self.seek(self.current_frame + amount)

    def toggle_play(self):
        if not self.document:
            return
        if self.playing:
            self.pause()
        else:
            if self.current_frame >= self.frame_max:
                self.seek(0)
            self.playing = True
            self.play_clock = time.perf_counter()
            self.frame_accumulator = 0.0
            self.status_var.set("Reproduciendo…")

    def pause(self):
        self.playing = False
        if self.document:
            self.status_var.set("Pausado.")

    def _tick(self):
        try:
            now = time.perf_counter()
            if self.playing and self.document:
                elapsed = min(0.25, max(0.0, now - self.play_clock))
                self.play_clock = now
                speed_text = self.speed.get().replace("x", "")
                multiplier = as_float(speed_text, 1.0)
                self.frame_accumulator += elapsed * self.document.framerate * multiplier
                step = int(self.frame_accumulator)
                if step > 0:
                    self.frame_accumulator -= step
                    next_frame = self.current_frame + step
                    if next_frame > self.frame_max:
                        looping = True
                        if self.current_symbol == self.document.root_name and isinstance(self.document.stage_instance, dict):
                            loop_code = str(self.document.stage_instance.get("LP", "LP")).upper().removesuffix("R")
                            looping = loop_code not in ("PO", "PLAYONCE", "PLAY_ONCE", "SF", "SINGLEFRAME")
                        if looping:
                            next_frame %= (self.frame_max + 1)
                            self.seek(next_frame)
                        else:
                            self.seek(self.frame_max)
                            self.pause()
                    else:
                        self.seek(next_frame)
            self.after(16, self._tick)
        except Exception as exc:
            self.pause()
            self.status_var.set(f"Error de reproducción: {exc}")
            self.after(80, self._tick)

    def _update_info(self):
        if not self.document:
            return
        count = self.document.frame_count(self.current_symbol)
        labels = self.document.labels_at(self.current_symbol, self.current_frame)
        label_text = " · ".join(labels) if labels else "sin etiqueta"
        self.frame_var.set(f"Fotograma {self.current_frame + 1}/{count} · {label_text}")
        self.info_var.set(
            f"FPS: {self.document.framerate:g}\n"
            f"Fotogramas: {count}\n"
            f"Capas: {len(self.document.layer_names(self.current_symbol))}\n"
            f"Sprites: {len(self.document.sprites)}"
        )

    def render_now(self):
        if not self.document or not self.renderer:
            return
        width = max(200, self.canvas.winfo_width())
        height = max(200, self.canvas.winfo_height())
        try:
            image, command_count = self.renderer.render(
                self.current_symbol, self.current_frame, width, height, self.zoom.get()
            )
            self.last_render = image
            self.photo = ImageTk.PhotoImage(image)
            self.canvas.delete("all")
            self.canvas.create_image(width // 2, height // 2, image=self.photo, anchor=tk.CENTER)
            if command_count == 0:
                self.canvas.create_text(
                    width // 2, height // 2,
                    text="No hay sprites visibles en este fotograma",
                    fill="#e2e2e2", font=("Segoe UI", 12)
                )
        except Exception as exc:
            self.status_var.set(f"Error renderizando: {exc}")

    def _on_canvas_resize(self, _event=None):
        if self._resize_job:
            self.after_cancel(self._resize_job)
        self._resize_job = self.after(90, self.render_now)

    def _on_window_configure(self, _event=None):
        # Canvas has its own resize binding; this keeps the preview responsive.
        pass

    def _zoom_changed(self, _event=None):
        value = self.zoom_label_var.get()
        mapping = {
            "Ajustar": 1.0, "75%": 0.75, "100%": 1.0,
            "125%": 1.25, "150%": 1.5, "200%": 2.0,
        }
        self.zoom.set(mapping.get(value, 1.0))
        self.render_now()

    def _mouse_zoom(self, event):
        self._change_zoom(1.1 if event.delta > 0 else 1 / 1.1)

    def _change_zoom(self, multiplier):
        self.zoom.set(max(0.2, min(4.0, self.zoom.get() * multiplier)))
        self.render_now()

    def export_frame(self):
        if self.last_render is None:
            return
        output = filedialog.asksaveasfilename(
            title="Guardar fotograma",
            defaultextension=".png",
            filetypes=(("PNG", "*.png"),),
            initialfile=f"{self.current_symbol.replace(' ', '_')}_{self.current_frame + 1:04d}.png",
        )
        if output:
            try:
                self.last_render.save(output, "PNG")
                self.status_var.set(f"PNG guardado: {output}")
            except Exception as exc:
                messagebox.showerror("No se pudo guardar", str(exc))


def main():
    app = FlxAnimateViewer()
    app.mainloop()


if __name__ == "__main__":
    main()
