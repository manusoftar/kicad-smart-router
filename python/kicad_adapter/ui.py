"""The window opened by the KiCad toolbar button. All decisions live in :mod:`.workflow`."""

from __future__ import annotations

import threading
import traceback

import wx
from kipy.proto.board.board_types_pb2 import BoardLayer

import pcb_optimizer as po

from . import version
from .apply import DISCLAIMER, ApplyDrcRegression
from .session import connect
from .workflow import Options, apply_plan, board_parts, describe, make_plan

TITLE = "KiCad Smart Router"


class Window(wx.Frame):
    def __init__(self, kicad, board):
        super().__init__(None, title=f"{TITLE} - {board.name}", size=(760, 640),
                         style=wx.DEFAULT_FRAME_STYLE | wx.STAY_ON_TOP)
        self.kicad, self.board = kicad, board
        self.plan = None
        self.cancel = threading.Event()
        self.worker = None

        panel = wx.Panel(self)
        warning = wx.StaticText(panel, label=DISCLAIMER)
        warning.Wrap(720)

        self.place = wx.CheckBox(panel, label="Move and rotate components")
        self.route = wx.CheckBox(panel, label="Route tracks")
        self.single = wx.CheckBox(panel, label="Single-sided board, copper on:")
        copper = [int(BoardLayer.BL_B_Cu), int(BoardLayer.BL_F_Cu)]
        self.layers = copper
        self.layer = wx.Choice(panel, choices=[board.get_layer_name(x) for x in copper])
        self.layer.SetSelection(0)
        self.gap = wx.SpinCtrlDouble(panel, min=0, max=10, initial=1.0, inc=0.5)
        self.gap.SetDigits(1)
        self.drc = wx.CheckBox(
            panel, label="After applying, run KiCad's DRC and undo if it finds new errors")
        self.place.SetValue(True)
        self.route.SetValue(True)
        self.drc.SetValue(True)

        self.output = wx.TextCtrl(panel, style=wx.TE_MULTILINE | wx.TE_READONLY)
        self.output.SetValue(
            "Before pressing Run, LOCK in KiCad everything that must stay where it is: above all "
            "connectors, switches, LEDs and anything that has to match an enclosure. The engine "
            "knows nothing about them and will move them if that shortens the wiring.\n\n"
            "When routing, every track and via that is not locked is removed and routed again; "
            "lock the ones you want to keep.\n\n"
            "Nothing is changed until you press Apply.")
        self.status = wx.StaticText(panel, label="Ready")
        self.gauge = wx.Gauge(panel)
        self.run_button = wx.Button(panel, label="Run")
        self.cancel_button = wx.Button(panel, label="Cancel")
        self.apply_button = wx.Button(panel, label="Apply...")
        self.cancel_button.Disable()
        self.apply_button.Disable()

        layer_row = wx.BoxSizer(wx.HORIZONTAL)
        layer_row.Add(self.single, 0, wx.ALIGN_CENTER_VERTICAL)
        layer_row.Add(self.layer, 0, wx.LEFT, 6)
        gap_row = wx.BoxSizer(wx.HORIZONTAL)
        gap_row.Add(wx.StaticText(panel, label="Minimum gap between components (mm):"), 0,
                    wx.ALIGN_CENTER_VERTICAL)
        gap_row.Add(self.gap, 0, wx.LEFT, 6)
        try:
            self.version_text = version.line(po.engine_version()["engine_version"])
        except Exception as e:  # noqa: BLE001  (the window must open even without a working engine)
            self.version_text = f"{version.without_engine()} ({type(e).__name__})"
        self.version_label = wx.StaticText(panel, label=self.version_text)
        self.version_label.SetForegroundColour(wx.Colour(110, 110, 110))
        self.parts = []
        self.board_choice = wx.Choice(panel, choices=[])
        self.show_button = wx.Button(panel, label="Select it in KiCad")
        self.show_button.Disable()
        self.board_choice.Disable()
        show_row = wx.BoxSizer(wx.HORIZONTAL)
        show_row.Add(wx.StaticText(panel, label="Board of the report:"), 0,
                     wx.ALIGN_CENTER_VERTICAL)
        show_row.Add(self.board_choice, 1, wx.LEFT, 6)
        show_row.Add(self.show_button, 0, wx.LEFT, 6)
        buttons = wx.BoxSizer(wx.HORIZONTAL)
        buttons.Add(self.run_button)
        buttons.Add(self.cancel_button, 0, wx.LEFT, 8)
        buttons.AddStretchSpacer()
        buttons.Add(self.apply_button)

        root = wx.BoxSizer(wx.VERTICAL)
        everything = wx.EXPAND | wx.LEFT | wx.RIGHT | wx.TOP
        root.Add(warning, 0, everything, 10)
        for item in (self.place, self.route):
            root.Add(item, 0, wx.LEFT | wx.TOP, 10)
        root.Add(layer_row, 0, wx.LEFT | wx.TOP, 10)
        root.Add(gap_row, 0, wx.LEFT | wx.TOP, 10)
        root.Add(self.drc, 0, wx.LEFT | wx.TOP, 10)
        root.Add(self.output, 1, everything, 10)
        root.Add(show_row, 0, everything, 10)
        root.Add(self.status, 0, everything, 10)
        root.Add(self.gauge, 0, everything, 10)
        root.Add(buttons, 0, wx.EXPAND | wx.ALL, 10)
        root.Add(self.version_label, 0, wx.ALIGN_RIGHT | wx.RIGHT | wx.BOTTOM, 10)
        panel.SetSizer(root)

        self.run_button.Bind(wx.EVT_BUTTON, self.on_run)
        self.cancel_button.Bind(wx.EVT_BUTTON, lambda _e: self.cancel.set())
        self.apply_button.Bind(wx.EVT_BUTTON, self.on_apply)
        self.show_button.Bind(wx.EVT_BUTTON, self.on_show)
        self.Bind(wx.EVT_CLOSE, self.on_close)

    def options(self) -> Options:
        layer = self.layers[self.layer.GetSelection()] if self.single.GetValue() else None
        return Options(self.place.GetValue(), self.route.GetValue(), layer, self.gap.GetValue())

    def busy(self, running: bool) -> None:
        for item in (self.run_button, self.place, self.route, self.single, self.layer, self.gap):
            item.Enable(not running)
        self.cancel_button.Enable(running)
        self.apply_button.Enable(not running and self.plan is not None and self.plan.can_apply)

    def on_run(self, _event) -> None:
        self.plan = None
        self.cancel.clear()
        self.busy(True)
        self.output.SetValue("Working. KiCad stays usable, but if you edit the board now the "
                             "result cannot be applied.")
        options = self.options()

        def progress(stage, _fraction, message):
            wx.CallAfter(self.show_progress, f"{stage}: {message}")

        def work():
            try:
                plan = make_plan(self.board, options, on_progress=progress, cancel=self.cancel)
            except po.Cancelled:
                wx.CallAfter(self.finished, None, "Cancelled. Nothing was changed.")
            except Exception as e:  # noqa: BLE001  (shown to the user; KiCad hides our stderr)
                wx.CallAfter(self.finished, None,
                             f"Failed. Nothing was changed.\n\n{type(e).__name__}: {e}\n\n"
                             f"{traceback.format_exc()}")
            else:
                wx.CallAfter(self.finished, plan, describe(plan))

        self.worker = threading.Thread(target=work, daemon=True)
        self.worker.start()

    def show_progress(self, text: str) -> None:
        self.status.SetLabel(text)
        self.gauge.Pulse()

    def finished(self, plan, text: str) -> None:
        self.plan = plan
        self.fill_boards(plan)
        self.output.SetValue(f"{self.version_text}\n\n{text}")
        self.status.SetLabel("Ready")
        self.gauge.SetValue(0)
        self.busy(False)

    def fill_boards(self, plan) -> None:
        """List the boards of the report so each number can be found in the PCB editor."""
        self.parts = board_parts(plan.extraction) if plan is not None else []
        many = len(self.parts) > 1
        self.board_choice.Set([name for name, _ in self.parts])
        if self.parts:
            self.board_choice.SetSelection(0)
        self.board_choice.Enable(many)
        self.show_button.Enable(many)

    def on_show(self, _event) -> None:
        at = self.board_choice.GetSelection()
        if at < 0 or at >= len(self.parts):
            return
        name, items = self.parts[at]
        try:
            self.board.clear_selection()
            self.board.add_to_selection(items)
            self.status.SetLabel(f"{name}: its {len(items)} part(s) are selected in KiCad")
        except Exception as e:  # noqa: BLE001
            self.status.SetLabel(f"Could not select in KiCad: {e}")

    def ask(self, message: str, title: str) -> bool:
        with wx.MessageDialog(self, message, title,
                              wx.YES_NO | wx.NO_DEFAULT | wx.ICON_WARNING) as dialog:
            return dialog.ShowModal() == wx.ID_YES

    def on_apply(self, _event) -> None:
        def confirm(summary):
            return self.ask(f"{DISCLAIMER}\n\nThis run {summary.text()}\n\nApply it?", TITLE)

        self.apply_to_board(confirm, self.drc.GetValue())

    def apply_to_board(self, confirm, check_drc: bool) -> None:
        self.status.SetLabel("Applying...")
        try:
            result = apply_plan(self.kicad, self.board, self.plan, confirm, check_drc)
        except ApplyDrcRegression as e:
            found = "\n".join(f"  {kind}: {count} new" for kind, count in sorted(e.regressions.items()))
            only_silk = all(kind.startswith("silk_") for kind in e.regressions)
            note = ("\n\nAll of them are about the silkscreen (labels), which this tool does not "
                    "arrange." if only_silk else "")
            self.status.SetLabel("Rolled back")
            if self.ask(f"KiCad's DRC found new errors, so the change was undone:\n\n{found}{note}"
                        "\n\nApply anyway, without the DRC check?", TITLE):
                self.apply_to_board(lambda _summary: True, False)
            return
        except Exception as e:  # noqa: BLE001
            self.status.SetLabel("Not applied")
            self.output.AppendText(f"\n\nNOT APPLIED: {e}")
            return
        self.plan = None
        self.apply_button.Disable()
        self.status.SetLabel("Applied")
        text = ("\n\nAPPLIED as a single step: Ctrl+Z in KiCad undoes all of it.\n"
                f"Backup of the previous board: {result.backup_path}")
        if result.summary.stale_zones:
            text += "\nNow press B in KiCad to refill the copper zones."
        self.output.AppendText(text)

    def on_close(self, event) -> None:
        # Stop the engine before leaving, so no process is left behind.
        self.cancel.set()
        if self.worker and self.worker.is_alive():
            self.worker.join(timeout=10)
        event.Skip()


def main() -> None:
    app = wx.App()
    try:
        po.find_engine()
        kicad, board = connect(timeout_ms=60_000)
        Window(kicad, board).Show()
    except Exception as e:  # noqa: BLE001
        wx.MessageBox(f"{type(e).__name__}: {e}", f"{TITLE}: cannot start", wx.ICON_ERROR)
        return
    app.MainLoop()
