# This Source Code Form is subject to the terms of the Mozilla Public
# License, v. 2.0. If a copy of the MPL was not distributed with this
# file, You can obtain one at https://mozilla.org/MPL/2.0/.

"""Check the line coverage that `dotnet test --collect "XPlat Code Coverage"` measured (REQ-NFR-011).

coverlet.collector has no threshold of its own, so the `dotnet` job of
.github/workflows/ci.yml runs

    python scripts/dotnet_coverage.py <results directory> <assembly> <least percentage>

The report has to be there, cover exactly that assembly and hold at least one
hit. Anything else is lost data, not low coverage, and is reported as such.
"""
import pathlib
import sys
import xml.etree.ElementTree as ElementTree

LOST = "The tests passed, so this is lost coverage data, not low coverage: re-run the job."


class CoverageError(Exception):
    """Why the coverage is not accepted."""


def check(results, assembly, least):
    """The covered and all lines of `assembly`; raises CoverageError below `least` percent."""
    reports = sorted(pathlib.Path(results).rglob("coverage.cobertura.xml"))
    if len(reports) != 1:
        raise CoverageError(f"expected one coverage report in {results}, found {len(reports)}. {LOST}")
    try:
        root = ElementTree.parse(reports[0]).getroot()
        covered, lines = int(root.attrib["lines-covered"]), int(root.attrib["lines-valid"])
    except (ElementTree.ParseError, KeyError, ValueError) as error:
        raise CoverageError(f"unreadable coverage report {reports[0]}: {error!r}. {LOST}") from error
    measured = sorted(package.get("name", "") for package in root.iter("package"))
    if measured != [assembly]:
        raise CoverageError(f"the report covers {measured}, expected only {assembly}. {LOST}")
    if covered <= 0 or lines <= 0:
        raise CoverageError(f"the report has no hit in the {lines} lines of {assembly}. {LOST}")
    if covered * 100 < least * lines:
        raise CoverageError(
            f"line coverage of {assembly} is {covered * 100 / lines:.2f}% "
            f"({covered} of {lines}), below {least}%")
    return covered, lines


def main(args):
    if len(args) != 3:
        sys.exit("usage: dotnet_coverage.py <results directory> <assembly> <least percentage>")
    results, assembly, least = args[0], args[1], int(args[2])
    try:
        covered, lines = check(results, assembly, least)
    except CoverageError as error:
        sys.exit(f"error: {error}")
    print(f"{assembly}: {covered * 100 / lines:.2f}% of lines covered ({covered} of {lines}); "
          f"at least {least}% required")


if __name__ == "__main__":
    main(sys.argv[1:])
