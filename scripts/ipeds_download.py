#!/usr/bin/env python3
"""Download the two IPEDS files of a year that `nuanalytics db ipeds-import` reads.

HD{year} has the institutions and C{year}_A the degrees they awarded. IPEDS publishes both once a
year, some months after the survey, and may correct the completions a year later.

    python3 scripts/ipeds_download.py                    # the newest year there is
    python3 scripts/ipeds_download.py 2024 2025          # these years
    python3 scripts/ipeds_download.py --dir ~/ipeds      # into this folder (default: ./ipeds_data)
    python3 scripts/ipeds_download.py 2024 --force       # again, to get a correction

A file is saved only once all of it is here and can be read as the data it should be, so a failed
download leaves nothing behind. The script does not import anything: it ends with the command that
does. It needs Python 3.9 or newer and nothing else.
"""

from __future__ import annotations

import argparse
import contextlib
import csv
import datetime
import http.client
import io
import lzma
import os
import re
import shlex
import sys
import tempfile
import time
import urllib.error
import urllib.request
import zipfile
import zlib
from pathlib import Path
from typing import TYPE_CHECKING
from urllib.parse import urlsplit

if TYPE_CHECKING:
    from collections.abc import Iterator
    from urllib.response import addinfourl

IPEDS = "https://nces.ed.gov/ipeds"
BY_HAND = f"{IPEDS}/datacenter/DataFiles.aspx"

# Where IPEDS keeps its files, newest address first. Not every year is at both.
FOLDERS = ("complete-data-files", "datacenter/data")

# The columns that show a file to be what its name says.
COLUMNS = {
    "HD": ("UNITID", "INSTNM"),
    "C": ("UNITID", "CIPCODE", "MAJORNUM", "AWLEVEL", "CTOTALT"),
}

SECONDS_TO_WAIT = 60
TRIES = 3
# Far more than any of these files, which take up to 50 MB unpacked.
MOST_BYTES = 500_000_000
# And than any line of them.
LONGEST_LINE = 100_000


class NotPublished(Exception):
    """IPEDS has no such file."""


class Failed(Exception):
    """The file is not here, for another reason."""


def shown(text: str) -> str:
    """Text of a server or a file, without what could steer the terminal."""
    return "".join(letter if letter.isprintable() else "?" for letter in text)


def size_in(header: str | None) -> int | None:
    """The size that a `Content-Length` gives, if it is a number."""
    return (
        int(header) if header and re.fullmatch("[0-9]{1,15}", header.strip()) else None
    )


class SameSite(urllib.request.HTTPRedirectHandler):
    """Follows an answer that leads elsewhere only on the same server, and never out of https."""

    def redirect_request(self, req, fp, code, msg, headers, newurl):
        old, new = urlsplit(req.full_url), urlsplit(newurl)
        is_upgrade = (old.scheme, new.scheme) == ("http", "https")
        same_place = is_upgrade or (old.scheme, old.port) == (new.scheme, new.port)
        if old.hostname != new.hostname or not same_place:
            raise Failed(f"{req.full_url} leads to another site, {newurl}")
        return super().redirect_request(req, fp, code, msg, headers, newurl)


OPENER = urllib.request.build_opener(SameSite)


def names_of(year: int) -> tuple[str, str]:
    """The names of a year's two files, without an ending."""
    return f"HD{year}", f"C{year}_A"


@contextlib.contextmanager
def asked(url: str, method: str = "GET") -> Iterator[addinfourl]:
    """The server's answer, asked for again when it is busy or cannot be reached."""
    request = urllib.request.Request(
        url, method=method, headers={"User-Agent": "ipeds-download"}
    )
    for left in reversed(range(TRIES)):
        try:
            answer = OPENER.open(request, timeout=SECONDS_TO_WAIT)
            break
        except urllib.error.HTTPError as error:
            error.close()
            if error.code in (404, 410):
                raise NotPublished(url) from None
            if error.code < 500 or left == 0:
                raise Failed(
                    f"the server refused {url}: {error.code} {error.reason}"
                ) from None
        except (OSError, http.client.HTTPException) as error:
            if left == 0:
                reason = getattr(error, "reason", error)
                raise Failed(f"could not reach {url}: {reason}") from None
        time.sleep(2 ** (TRIES - left))
    with answer:
        yield answer


def size_on_server(base: str, name: str) -> tuple[str, int | None]:
    """The address of a file and its size, where the server gives one."""
    for folder in FOLDERS:
        url = f"{base}/{folder}/{name}.zip"
        try:
            with asked(url, "HEAD") as answer:
                return url, size_in(answer.headers.get("Content-Length"))
        except NotPublished:
            continue
    raise NotPublished(name)


def newest_year(base: str, today: datetime.date) -> int:
    """The newest year that has both files."""
    for year in range(today.year, today.year - 5, -1):
        try:
            for name in names_of(year):
                size_on_server(base, name)
            return year
        except NotPublished:
            continue
    raise Failed(f"no year from {today.year - 4} to {today.year} has both files")


def download(url: str, to: Path) -> None:
    """Save what is at `url` as `to`, all of it or an error."""
    with asked(url) as answer, to.open("wb") as file:
        expected = size_in(answer.headers.get("Content-Length"))
        received = 0
        try:
            while block := answer.read(1 << 16):
                received += len(block)
                if received > MOST_BYTES:
                    raise Failed(f"{url} is larger than any IPEDS file")
                file.write(block)
        except (OSError, http.client.HTTPException) as error:
            raise Failed(f"the download of {url} broke off: {error}") from None
    if expected is not None and expected != received:
        raise Failed(
            f"the download of {url} broke off after {received:,} of {expected:,} bytes"
        )


def lines_of(text: io.TextIOWrapper) -> Iterator[str]:
    """The lines of a file, none of which may fill the memory."""
    while line := text.readline(LONGEST_LINE):
        if len(line) == LONGEST_LINE and not line.endswith("\n"):
            raise Failed("a line in it is longer than any of an IPEDS file")
        yield line


def rows_in(archive: Path, name: str) -> dict[str, int]:
    """The rows of each data file in a ZIP. Fails when it is not the file `name` says."""
    kind = "HD" if name.startswith("HD") else "C"
    rows = {}
    try:
        with zipfile.ZipFile(archive) as files:
            # A small ZIP can unpack to far more than there is memory or time for.
            if sum(member.file_size for member in files.infolist()) > MOST_BYTES:
                raise Failed(f"{name}.zip unpacks to more than any IPEDS file")
            damaged = files.testzip()
            if damaged:
                raise Failed(f"{name}.zip is damaged: {damaged} cannot be unpacked")
            for member in files.namelist():
                if re.fullmatch(
                    rf"{name}(_rv)?\.csv", Path(member).name, re.IGNORECASE
                ):
                    # Some years are not in UTF-8. The names of the columns and the ends of the
                    # lines are the same in what they are in.
                    text = io.TextIOWrapper(
                        files.open(member),
                        encoding="utf-8-sig",
                        errors="replace",
                        newline="",
                    )
                    with text:
                        table = csv.reader(lines_of(text))
                        header = [column.strip().upper() for column in next(table, [])]
                        missing = [
                            column for column in COLUMNS[kind] if column not in header
                        ]
                        if missing:
                            raise Failed(f"{member} has no column {', '.join(missing)}")
                        rows[member] = sum(1 for row in table if row)
    except csv.Error as error:
        raise Failed(f"{name}.zip has a file that is no table: {error}") from None
    except (zlib.error, lzma.LZMAError, OSError, RuntimeError) as error:
        # Broken or locked inside. The second has what the module does not support, too.
        raise Failed(f"{name}.zip cannot be unpacked: {error}") from None
    except (zipfile.BadZipFile, EOFError) as error:
        raise Failed(
            f"what the server sent for {name} is not a ZIP file ({error}). It may be a page that "
            "asks for something"
        ) from None
    if not any(rows.values()):
        raise Failed(f"{name}.zip has no {name}.csv with any rows")
    return rows


def here_already(folder: Path, name: str) -> list[Path]:
    """The files in `folder` that the importer would take for `name`, whatever their case."""
    wanted = re.compile(rf"{name}(_rv)?\.(csv|zip)", re.IGNORECASE)
    return sorted(path for path in folder.iterdir() if wanted.fullmatch(path.name))


def get(base: str, name: str, folder: Path, force: bool) -> None:
    """Have `name`.zip in `folder`, and say what was done."""
    target = folder / f"{name}.zip"
    present = here_already(folder, name)
    url, size = size_on_server(base, name)
    if present and not force:
        found = ", ".join(path.name for path in present)
        note = "Use --force to download it again."
        if size is not None and target.exists() and target.stat().st_size != size:
            note = "The server has another version now. " + note
        print(f"  {name}: {found} is there already. {note}")
        return
    descriptor, part = tempfile.mkstemp(prefix=f".{name}-", suffix=".part", dir=folder)
    os.close(descriptor)
    try:
        download(url, Path(part))
        rows = rows_in(Path(part), name)
        os.chmod(part, 0o644)
        os.replace(part, target)
    finally:
        with contextlib.suppress(FileNotFoundError):
            os.unlink(part)
    read = ", ".join(
        f"{shown(Path(member).name)} with {count:,} rows"
        for member, count in rows.items()
    )
    print(f"  {name}: saved {target} ({target.stat().st_size:,} bytes), {read}")
    others = [path.name for path in present if path.suffix.lower() == ".csv"]
    if others:
        print(
            f"    Note: the importer takes {', '.join(others)} before the ZIP. Move it away first."
        )


def year_of(text: str) -> int:
    """A year from the command line."""
    if not re.fullmatch(r"(19[89]|20[0-9])[0-9]", text):
        raise argparse.ArgumentTypeError(f"{text!r} is not a survey year such as 2024")
    return int(text)


def run(
    arguments: list[str], base: str = IPEDS, today: datetime.date | None = None
) -> int:
    """The script. Returns its exit code."""
    parser = argparse.ArgumentParser(
        description=(__doc__ or "").split("\n\n")[0],
        epilog="A year is the one in the file names: 2024 has the degrees awarded in 2023-2024.",
    )
    parser.add_argument(
        "years", nargs="*", type=year_of, metavar="YEAR", help="default: the newest"
    )
    parser.add_argument(
        "--dir", type=Path, default=Path("ipeds_data"), help="default: ./ipeds_data"
    )
    parser.add_argument(
        "--force", action="store_true", help="download what is there already too"
    )
    options = parser.parse_args(arguments)
    folder: Path = options.dir.expanduser()
    failures = 0
    done = []
    try:
        folder.mkdir(parents=True, exist_ok=True)
        years = sorted(set(options.years)) or [
            newest_year(base, today or datetime.date.today())
        ]
        for year in years:
            print(f"IPEDS {year}, degrees awarded in {year - 1}-{year}")
            failed = 0
            for name in names_of(year):
                try:
                    get(base, name, folder, options.force)
                except NotPublished:
                    failed += 1
                    print(f"  {name}: IPEDS has not published it.", file=sys.stderr)
                except Failed as error:
                    failed += 1
                    print(f"  {name}: {shown(str(error))}", file=sys.stderr)
            failures += failed
            if not failed:
                done.append(year)
    except Failed as error:
        failures += 1
        print(shown(str(error)), file=sys.stderr)
    except OSError as error:
        failures += 1
        print(f"cannot write to {folder}: {error}", file=sys.stderr)
    if failures:
        print(f"\nSee what there is, or save it by hand, at {BY_HAND}", file=sys.stderr)
    if done:
        print("\nTo import, after `nuanalytics db login`:")
        for year in done:
            print(
                f"  nuanalytics db ipeds-import --year {year} --dir {shlex.quote(str(folder))}"
            )
    return 1 if failures else 0


if __name__ == "__main__":
    try:
        # What was done shows while the next file is on its way, and in order with the errors.
        if isinstance(sys.stdout, io.TextIOWrapper):
            sys.stdout.reconfigure(line_buffering=True)
        sys.exit(run(sys.argv[1:]))
    except KeyboardInterrupt:
        sys.exit(130)
