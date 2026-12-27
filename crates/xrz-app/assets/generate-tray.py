#!/usr/bin/env python3
"""从品牌母版重建托盘图标透明度轮廓。"""
from brand_assets import HERE, tray_mask


if __name__ == "__main__":
    mask = tray_mask()
    (HERE / "tray.alpha").write_bytes(mask)
    print("tray.alpha", len(mask))
