"""Things that behave differently on Windows: line endings, text encoding, console windows."""

import pcb_optimizer as po


class FakeBoard:
    name = "placa.kicad_pcb"
    text = '(kicad_pcb\n  (net 1 "SEÑAL_µ")\n)\n'

    def __init__(self, folder):
        self.folder = folder

    def get_as_string(self):
        return self.text

    def get_project(self):
        return type("Project", (), {"path": str(self.folder)})()


def test_backup_keeps_the_board_byte_for_byte(tmp_path):
    from kicad_adapter.backup import restore_to_file, write_backup

    board = FakeBoard(tmp_path)
    path = write_backup(board)
    assert path.read_bytes() == board.text.encode("utf-8")
    restore_to_file(path, tmp_path / "restored.kicad_pcb")
    assert (tmp_path / "restored.kicad_pcb").read_bytes() == board.text.encode("utf-8")


def test_non_ascii_names_survive_the_engine(tmp_path):
    from test_roundtrip import make_design

    design = make_design()
    names = {"n1": "SEÑAL_µ", "n2": "Ω_ñ/+3V3"}
    for net in design.nets:
        net.id = net.name = names[net.id]
    for footprint in design.footprints:
        for pad in footprint.pads:
            pad.net = names[pad.net]
    solution = po.Optimizer().optimize(design)
    assert {r["net"] for r in solution.routes} == set(names.values())
