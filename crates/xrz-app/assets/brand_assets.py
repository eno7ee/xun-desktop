"""本地品牌资源导出。只有重建资源时才需要 librsvg 与 GdkPixbuf。"""
import ctypes as ct
import ctypes.util
from pathlib import Path
import math
import re
import xml.etree.ElementTree as ET

HERE = Path(__file__).resolve().parent
MASTER = HERE / "app-icon.svg"
ET.register_namespace("", "http://www.w3.org/2000/svg")


def bind(library, name, result, *args):
    path = ctypes.util.find_library(library)
    if not path:
        raise RuntimeError(f"未找到 {library}")
    fn = getattr(ct.CDLL(path), name)
    fn.restype, fn.argtypes = result, args
    return fn


P = ct.c_void_p
load_svg = bind("rsvg-2", "rsvg_handle_new_from_data", P, ct.c_char_p, ct.c_size_t, P)
pixbuf = bind("rsvg-2", "rsvg_handle_get_pixbuf", P, P)
pixels = bind("gdk_pixbuf-2.0", "gdk_pixbuf_get_pixels", P, P)
stride = bind("gdk_pixbuf-2.0", "gdk_pixbuf_get_rowstride", ct.c_int, P)
width = bind("gdk_pixbuf-2.0", "gdk_pixbuf_get_width", ct.c_int, P)
height = bind("gdk_pixbuf-2.0", "gdk_pixbuf_get_height", ct.c_int, P)
channels = bind("gdk_pixbuf-2.0", "gdk_pixbuf_get_n_channels", ct.c_int, P)
release = bind("gobject-2.0", "g_object_unref", None, P)


def rgba(root, size):
    root.set("width", str(size))
    root.set("height", str(size))
    data = ET.tostring(root, encoding="utf-8")
    handle = load_svg(data, len(data), None)
    if not handle:
        raise ValueError("无法解析 SVG")
    try:
        image = pixbuf(handle)
        if not image:
            raise ValueError("无法渲染 SVG")
        try:
            if (width(image), height(image), channels(image)) != (size, size, 4):
                raise ValueError("渲染尺寸或通道数错误")
            buf, step = pixels(image), stride(image)
            return b"".join(ct.string_at(buf + y * step, size * 4) for y in range(size))
        finally:
            release(image)
    finally:
        release(handle)


def transform_path(data):
    """将绝对路径居中放入 NSH 的 24 单位网格，标识占宽 80%。"""
    factor = 24 * 0.8 / (21 * math.pi)

    def point(value):
        return f"{12 + (float(value) - 50) * factor:.6f}"

    for command, values in re.findall(r"([A-Za-z])([^A-Za-z]*)", data):
        args = values.split()
        if command == "A":
            if len(args) != 7 or args[2] != "0":
                raise ValueError("仅支持无旋转弧")
            radii = [f"{float(value) * factor:.6f}" for value in args[:2]]
            args = [*radii, *args[2:5], *map(point, args[5:])]
        elif command in ("M", "L", "H", "V", "C", "Z"):
            args = list(map(point, args))
        else:
            raise ValueError(f"不支持的母版命令：{command}")
        yield command + " ".join(args)


def brand_path():
    root = ET.parse(MASTER).getroot()
    paths = root.findall("{*}g/{*}path")
    if (root.get("viewBox") != "0 0 100 100" or len(paths) != 3
            or any("transform" in node.attrib for node in root.iter())):
        raise ValueError("母版须为未变换的回锋与两段底笔")
    return "\n".join(" ".join(transform_path(path.attrib["d"])) for path in paths)


def tray_mask():
    """32 像素画布留出两侧各 2 像素；所有状态共用同一透明度。"""
    root = ET.fromstring('<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32">'
                         '<path transform="translate(-1.5 -1.5) scale(1.4583333333333333)"/>'
                         '</svg>')
    root[0].set("d", brand_path())
    return rgba(root, 32)[3::4]
