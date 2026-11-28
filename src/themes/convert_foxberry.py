"""Convert Foxberry's Zed theme (themes/zed/foxberry.json) to a gpui-component ThemeSet."""
import json, sys
src, out = sys.argv[1], sys.argv[2]
zed = json.load(open(src))
HIGHLIGHT_KEYS = ["editor.background", "editor.foreground", "editor.active_line.background",
    "editor.line_number", "editor.active_line_number", "editor.gutter.background",
    "error", "error.background", "warning", "warning.background", "info", "info.background",
    "success", "success.background", "hint", "hint.background", "created", "modified", "deleted",
    "conflict", "hidden", "ignored", "predictive", "renamed"]
themes = []
for theme in zed["themes"]:
    s = theme["style"]
    player = s["players"][0]
    light = "#EFF2F6"
    c = {
        "background": s["editor.background"], "foreground": s["text"],
        "border": s["border"], "window.border": s["border"],
        "accent.background": s["element.hover"], "accent.foreground": s["text"],
        "muted.background": s["element.background"], "muted.foreground": s["hint"],
        "caret": player["cursor"], "selection.background": "#C6CCD9",
        "popover.background": s["elevated_surface.background"], "popover.foreground": s["text"],
        "list.background": s["editor.background"], "list.even.background": s["editor.background"],
        "list.head.background": s["panel.background"], "list.hover.background": s["element.hover"],
        "list.active.background": s["element.selected"], "list.active.border": s["border.focused"],
        "list.highlight.foreground": s["text.accent"],
        "table.background": s["editor.background"], "table.even.background": s["editor.background"],
        "table.head.background": s["panel.background"], "table.head.foreground": s["text.muted"],
        "table.hover.background": s["element.hover"], "table.active.background": s["element.selected"],
        "table.active.border": s["border.focused"], "table.row.border": s["border.variant"],
        "input.border": s["border"], "ring": s["border.focused"],
        "primary.background": s["text.accent"], "primary.foreground": light,
        "primary.hover.background": "#658ACD", "primary.active.background": "#3F79A8",
        "secondary.background": s["element.background"], "secondary.foreground": s["text"],
        "secondary.hover.background": s["element.hover"], "secondary.active.background": s["element.selected"],
        "danger.background": s["error"], "danger.foreground": light,
        "warning.background": s["warning"], "warning.foreground": light,
        "success.background": s["success"], "success.foreground": light,
        "info.background": s["info"], "info.foreground": light,
        "link.foreground": "#3F79A8", "link.hover.foreground": s["link_text.hover"],
        "link.active.foreground": "#3F79A8",
        "scrollbar.background": "#00000000", "scrollbar.thumb.background": s["scrollbar.thumb.background"],
        "scrollbar.thumb.hover.background": s["scrollbar.thumb.hover_background"],
        "sidebar.background": s["panel.background"], "sidebar.foreground": s["text"],
        "sidebar.border": s["border.variant"], "sidebar.accent.background": s["element.selected"],
        "sidebar.accent.foreground": s["text"], "sidebar.primary.background": s["text.accent"],
        "sidebar.primary.foreground": light,
        "tab.background": "#00000000", "tab.foreground": s["text.muted"],
        "tab.active.background": s["tab.active_background"], "tab.active.foreground": s["text"],
        "tab_bar.background": s["tab_bar.background"], "tab_bar.segmented.background": s["tab_bar.background"],
        "title_bar.background": s["title_bar.background"], "title_bar.border": s["border"],
        "status_bar.background": s["status_bar.background"], "status_bar.border": s["border"],
        "accordion.background": s["editor.background"],
        "group_box.background": s["panel.background"], "group_box.foreground": s["text"],
        "description_list_label.foreground": s["text"],
        "drag_border": s["border.focused"], "drop_target.background": s["drop_target.background"],
        "skeleton.background": s["element.background"], "switch.background": s["border"],
        "slider.bar.background": s["text.accent"], "slider.thumb.background": light,
        "progress_bar.background": s["text.accent"],
        "chart.1": "#658ACD", "chart.2": "#3B95A9", "chart.3": "#489784", "chart.4": "#619756",
        "chart.5": "#B077AB", "chart.bullish": s["success"], "chart.bearish": s["error"],
        "chart.grid": s["border.variant"],
        "overlay": "#2E34400d",
    }
    highlight = {k: s[k] for k in HIGHLIGHT_KEYS if k in s}
    highlight["editor.invisible"] = s["hidden"]
    highlight["syntax"] = s["syntax"]
    themes.append({"name": theme["name"], "mode": theme["appearance"], "colors": c, "highlight": highlight})
json.dump({
    "name": "Foxberry",
    "author": "Foxberry contributors (converted for nanosub from themes/zed/foxberry.json)",
    "url": "https://github.com/miskiewiczm/foxberry",
    "themes": themes,
}, open(out, "w"), indent=2)
open(out, "a").write("\n")
