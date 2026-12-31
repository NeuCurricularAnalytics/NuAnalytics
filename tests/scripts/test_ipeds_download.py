#!/usr/bin/env python3
"""Tests of scripts/ipeds_download.py against a small server that behaves as IPEDS does, and worse.

python3 tests/scripts/test_ipeds_download.py
"""

from __future__ import annotations

import contextlib
import datetime
import http.server
import importlib.util
import io
import sys
import tempfile
import threading
import unittest
import zipfile
from pathlib import Path
from typing import Any, ClassVar
from unittest import mock

SCRIPT = Path(__file__).resolve().parents[2] / "scripts" / "ipeds_download.py"
# Leave no cache beside the script.
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("ipeds_download", SCRIPT)
assert spec and spec.loader
ipeds = importlib.util.module_from_spec(spec)
sys.modules["ipeds_download"] = ipeds
spec.loader.exec_module(ipeds)

NEW, OLD = (f"/ipeds/{folder}/" for folder in ipeds.FOLDERS)
SCHOOLS = "\ufeffUNITID,INSTNM\r\n100654,Example\r\n100663,Other\r\n"
DEGREES = "UNITID, CIPCODE,MAJORNUM,AWLEVEL,CTOTALT\r\n100654,11.0101,1,5,7\r\n"


def packed(**files: str) -> bytes:
    """A ZIP of these files, whose names end in `.csv`."""
    data = io.BytesIO()
    with zipfile.ZipFile(data, "w", zipfile.ZIP_DEFLATED) as archive:
        for name, text in files.items():
            archive.writestr(f"{name}.csv", text.encode())
    return data.getvalue()


class Handler(http.server.BaseHTTPRequestHandler):
    """Answers with what the test put in `answers`: a body, a status, or a function."""

    answers: ClassVar[dict[str, Any]] = {}
    asked: ClassVar[list[tuple[str, str]]] = []

    def do_GET(self) -> None:
        self.asked.append((self.command, self.path))
        answer = self.answers.get(self.path, 404)
        if callable(answer):
            answer = answer()
        status, body, headers = 200, b"", {}
        if isinstance(answer, int):
            status = answer
        elif isinstance(answer, tuple):
            status, body, headers = answer
        else:
            body = answer
        self.send_response(status)
        for name, value in {"Content-Length": str(len(body)), **headers}.items():
            self.send_header(name, value)
        self.end_headers()
        if self.command == "GET":
            self.wfile.write(body)

    do_HEAD = do_GET

    def log_message(self, *_: object) -> None:
        pass


class Download(unittest.TestCase):
    def setUp(self) -> None:
        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)
        self.base = f"http://127.0.0.1:{self.server.server_port}/ipeds"
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name) / "ipeds"
        Handler.answers = {}
        Handler.asked = []
        waits = mock.patch.object(ipeds.time, "sleep")
        self.waits = waits.start()
        self.addCleanup(waits.stop)

    def run_it(self, *arguments: str) -> tuple[int, str, str]:
        """The exit code of the script and what it printed."""
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = ipeds.run(
                [*arguments, "--dir", str(self.folder)],
                self.base,
                datetime.date(2026, 12, 31),
            )
        return code, out.getvalue(), err.getvalue()

    def saved(self) -> list[str]:
        return sorted(path.name for path in self.folder.iterdir())

    def serve(self, year: int, folder: str = NEW) -> None:
        Handler.answers[f"{folder}HD{year}.zip"] = packed(**{f"hd{year}": SCHOOLS})
        Handler.answers[f"{folder}C{year}_A.zip"] = packed(**{f"c{year}_a": DEGREES})

    def test_a_year_is_saved_from_either_address(self) -> None:
        self.serve(2025)
        self.serve(2022, OLD)
        code, out, err = self.run_it("2025", "2022")
        self.assertEqual((code, err), (0, ""))
        self.assertEqual(
            self.saved(), ["C2022_A.zip", "C2025_A.zip", "HD2022.zip", "HD2025.zip"]
        )
        body = (self.folder / "HD2025.zip").read_bytes()
        self.assertEqual(body, Handler.answers[f"{NEW}HD2025.zip"])
        self.assertIn("hd2025.csv with 2 rows", out)
        self.assertIn(
            f"nuanalytics db ipeds-import --year 2022 --dir {self.folder}", out
        )

    def test_without_a_year_it_takes_the_newest_with_both_files(self) -> None:
        self.serve(2024)
        # The institutions of 2025 are out, and its degrees are not.
        Handler.answers[f"{NEW}HD2025.zip"] = packed(hd2025=SCHOOLS)
        code, out, _ = self.run_it()
        self.assertEqual(code, 0)
        self.assertIn("IPEDS 2024, degrees awarded in 2023-2024", out)
        self.assertEqual(self.saved(), ["C2024_A.zip", "HD2024.zip"])

    def test_what_is_not_published_is_said_and_the_rest_saved(self) -> None:
        Handler.answers[f"{NEW}HD2026.zip"] = packed(hd2026=SCHOOLS)
        code, out, err = self.run_it("2026")
        self.assertEqual(code, 1)
        self.assertIn("C2026_A: IPEDS has not published it.", err)
        self.assertIn("or save it by hand, at https://", err)
        self.assertEqual(self.saved(), ["HD2026.zip"])
        self.assertNotIn("ipeds-import", out)

    def test_a_refusal_is_said_and_leaves_nothing(self) -> None:
        for status in (401, 403, 429):
            with self.subTest(status):
                self.serve(2025)
                Handler.answers[f"{NEW}HD2025.zip"] = status
                code, _, err = self.run_it("2025")
                self.assertEqual(code, 1)
                self.assertIn(f"HD2025: the server refused {self.base}", err)
                self.assertIn(str(status), err)
                self.assertEqual(self.saved(), ["C2025_A.zip"])
        self.waits.assert_not_called()

    def test_a_refusal_ends_the_search_for_the_newest_year(self) -> None:
        self.serve(2024)
        Handler.answers[f"{NEW}HD2025.zip"] = 403
        Handler.answers[f"{NEW}HD2026.zip"] = 403
        code, _, err = self.run_it()
        self.assertEqual(code, 1)
        self.assertIn("refused", err)
        self.assertEqual(self.saved(), [], "not an older year in its place")

    def test_a_busy_server_is_asked_again(self) -> None:
        self.serve(2025)
        body = Handler.answers[f"{NEW}HD2025.zip"]
        busy = iter([503, body, 502, body])
        Handler.answers[f"{NEW}HD2025.zip"] = lambda: next(busy)
        self.assertEqual(self.run_it("2025")[0], 0)
        self.assertEqual(self.waits.call_count, 2)
        Handler.answers[f"{NEW}HD2025.zip"] = 503
        code, _, err = self.run_it("2025", "--force")
        self.assertEqual(code, 1)
        self.assertIn("503", err)

    def test_a_page_in_place_of_a_file_is_not_saved(self) -> None:
        self.serve(2025)
        Handler.answers[f"{NEW}HD2025.zip"] = b"<html>Please confirm</html>"
        code, _, err = self.run_it("2025")
        self.assertEqual(code, 1)
        self.assertIn("is not a ZIP file", err)
        self.assertEqual(self.saved(), ["C2025_A.zip"])

    def test_a_download_that_breaks_off_leaves_nothing(self) -> None:
        self.serve(2025)
        body = Handler.answers[f"{NEW}HD2025.zip"]
        Handler.answers[f"{NEW}HD2025.zip"] = (
            200,
            body,
            {"Content-Length": str(len(body) + 9)},
        )
        code, _, err = self.run_it("2025")
        self.assertEqual(code, 1)
        self.assertIn("broke off", err)
        self.assertEqual(self.saved(), ["C2025_A.zip"])

    def test_a_file_with_other_contents_is_not_saved(self) -> None:
        good = packed(hd2025=SCHOOLS)
        middle = good.index(b"hd2025.csv") + 14
        damaged = good[:middle] + bytes([good[middle] ^ 0xFF]) + good[middle + 1 :]
        # Marked as locked with a password, in both places that say so.
        locked = bytearray(good)
        locked[6] |= 1
        locked[good.index(b"PK\x01\x02") + 8] |= 1
        for body, says in [
            (packed(hd2025="UNITID,NAME\r\n1,A\r\n"), "has no column INSTNM"),
            (packed(hd2025="UNITID,INSTNM\r\n"), "with any rows"),
            (packed(readme="UNITID,INSTNM\r\n1,A\r\n"), "with any rows"),
            (damaged, "HD2025.zip"),
            (bytes(locked), "cannot be unpacked"),
        ]:
            with self.subTest(says):
                self.serve(2025)
                Handler.answers[f"{NEW}HD2025.zip"] = body
                code, _, err = self.run_it("2025")
                self.assertEqual(code, 1)
                self.assertIn(says, err)
                self.assertEqual(self.saved(), ["C2025_A.zip"])

    def test_a_file_that_is_there_is_kept_until_forced(self) -> None:
        self.serve(2025)
        self.run_it("2025")
        old = (self.folder / "HD2025.zip").read_bytes()
        Handler.asked = []
        _, out, _ = self.run_it("2025")
        self.assertIn("HD2025: HD2025.zip is there already. Use --force", out)
        self.assertNotIn("GET", [method for method, _ in Handler.asked])
        # The correction, which comes with both files.
        Handler.answers[f"{NEW}C2025_A.zip"] = packed(
            c2025_a=DEGREES, c2025_a_rv=DEGREES * 2
        )
        _, out, _ = self.run_it("2025")
        self.assertIn(
            "C2025_A.zip is there already. The server has another version now.", out
        )
        code, out, _ = self.run_it("2025", "--force")
        self.assertEqual(code, 0)
        self.assertIn("c2025_a.csv with 1 rows, c2025_a_rv.csv with 3 rows", out)
        self.assertEqual((self.folder / "HD2025.zip").read_bytes(), old)

    def test_a_failed_download_keeps_the_file_that_was_there(self) -> None:
        self.serve(2025)
        self.run_it("2025")
        old = (self.folder / "HD2025.zip").read_bytes()
        Handler.answers[f"{NEW}HD2025.zip"] = b"no"
        self.assertEqual(self.run_it("2025", "--force")[0], 1)
        self.assertEqual((self.folder / "HD2025.zip").read_bytes(), old)

    def test_a_csv_that_the_importer_would_take_first_is_named(self) -> None:
        self.serve(2025)
        self.folder.mkdir()
        (self.folder / "hd2025.csv").write_text(SCHOOLS)
        _, out, _ = self.run_it("2025")
        self.assertIn("HD2025: hd2025.csv is there already", out)
        _, out, _ = self.run_it("2025", "--force")
        self.assertIn("the importer takes hd2025.csv before the ZIP", out)

    def test_another_site_is_not_followed(self) -> None:
        self.serve(2025)
        elsewhere = f"http://localhost:{self.server.server_port}{NEW}C2025_A.zip"
        Handler.answers[f"{NEW}HD2025.zip"] = (302, b"", {"Location": elsewhere})
        code, _, err = self.run_it("2025")
        self.assertEqual(code, 1)
        self.assertIn("leads to another site", err)

    def test_a_redirect_is_checked_before_it_is_followed(self) -> None:
        self.serve(2025)
        elsewhere = f"http://localhost:{self.server.server_port}/elsewhere"
        Handler.answers[f"{NEW}HD2025.zip"] = (302, b"", {"Location": elsewhere})
        self.run_it("2025")
        self.assertNotIn("/elsewhere", [path for _, path in Handler.asked])
        follow = ipeds.SameSite().redirect_request
        for old, new, is_followed in [
            ("https://a.example/x", "https://a.example/y", True),
            ("http://a.example/x", "https://a.example/x", True),
            ("https://a.example/x", "http://a.example/x", False),
            ("https://a.example/x", "https://a.example:8443/x", False),
            ("https://a.example/x", "https://b.example/x", False),
            ("https://a.example/x", "ftp://a.example/x", False),
        ]:
            with self.subTest(f"{old} to {new}"):
                asked = ipeds.urllib.request.Request(old)
                if is_followed:
                    self.assertEqual(
                        follow(asked, None, 302, "", {}, new).full_url, new
                    )
                else:
                    with self.assertRaises(ipeds.Failed):
                        follow(asked, None, 302, "", {}, new)

    def test_a_hostile_answer_is_a_message_and_leaves_nothing(self) -> None:
        wide = "UNITID,INSTNM\r\n1," + "A" * 5_000 + "\r\n"
        broken = io.BytesIO()
        with zipfile.ZipFile(broken, "w", zipfile.ZIP_LZMA) as archive:
            archive.writestr("hd2025.csv", SCHOOLS * 50)
        middle = broken.getvalue().index(b"hd2025.csv") + 40
        lzma = bytearray(broken.getvalue())
        lzma[middle : middle + 20] = bytes(20)
        with zipfile.ZipFile(broken := io.BytesIO(), "w") as archive:
            archive.writestr("\x1b[31mX/hd2025.csv", "UNITID\r\n1\r\n")
        # The limits are made small, so that the files can be.
        small = {"MOST_BYTES": 4_000, "LONGEST_LINE": 1_000}
        for body, limits, says in [
            (
                packed(hd2025=SCHOOLS * 500),
                small,
                "unpacks to more than any IPEDS file",
            ),
            (packed(hd2025=wide), {"LONGEST_LINE": 1_000}, "a line in it is longer"),
            (
                packed(hd2025="A" * 5_000),
                {"LONGEST_LINE": 1_000},
                "a line in it is longer",
            ),
            (packed(hd2025=wide), {"field": 1_000}, "is no table"),
            (bytes(lzma), {}, "HD2025.zip"),
            (broken.getvalue(), {}, "?[31mX/hd2025.csv has no column INSTNM"),
        ]:
            with self.subTest(says):
                self.serve(2025)
                Handler.answers[f"{NEW}HD2025.zip"] = body
                field = ipeds.csv.field_size_limit(limits.get("field", 131_072))
                self.addCleanup(ipeds.csv.field_size_limit, field)
                named = {
                    name: value for name, value in limits.items() if name != "field"
                }
                with (
                    mock.patch.multiple(ipeds, **named)
                    if named
                    else contextlib.nullcontext()
                ):
                    code, _, err = self.run_it("2025")
                ipeds.csv.field_size_limit(field)
                self.assertEqual(code, 1)
                self.assertIn(says, err)
                self.assertNotIn("\x1b", err)
                self.assertEqual(self.saved(), ["C2025_A.zip"])

    def test_a_size_that_is_no_number_is_no_size(self) -> None:
        for header in (None, "", "\u00b2", "-5", "1e3", "9" * 5_000):
            self.assertIsNone(ipeds.size_in(header), header)
        self.assertEqual(ipeds.size_in(" 42 "), 42)

    def test_no_server_and_no_year(self) -> None:
        self.base = "http://127.0.0.1:9/ipeds"
        code, _, err = self.run_it("2025")
        self.assertEqual(code, 1)
        self.assertIn("could not reach", err)
        for wrong in ("25", "2o25", "1066"):
            with self.subTest(wrong), self.assertRaises(SystemExit):
                self.run_it(wrong)


if __name__ == "__main__":
    unittest.main()
