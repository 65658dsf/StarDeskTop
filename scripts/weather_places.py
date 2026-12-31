"""Rebuild the offline picker with Python 3 and Node.js (Intl country names).

Pass a directory containing ok_data_level3.csv and ok_geo.csv extracted from
https://github.com/xiangyuecn/AreaCity-JsSpider-StatsGov/releases/tag/2025.251231.260403
and cities15000.zip and admin1CodesASCII.txt from https://download.geonames.org/export/dump/.
Only names, aliases and approximate weather points are retained, not boundaries.
"""
import csv
import json
from collections import defaultdict
from pathlib import Path
import re
import subprocess
import sys
import zipfile

source = Path(sys.argv[1])
target = Path(__file__).resolve().parents[1] / "ui" / "weather-places.tsv"
csv.field_size_limit(10_000_000)
lines = []


def emit(level, name, aliases, point=None):
    # Preorder. One level per tab, then name, search aliases and optional
    # latitude/longitude in ten-thousandths of a degree.
    keys = dict.fromkeys(x.lower().replace(" ", "") for x in [name, *aliases] if x)
    if name in keys:
        del keys[name]
    fields = [name, " ".join(keys)]
    if point:
        fields.extend(str(round(float(v) * 10000)) for v in point)
    lines.append("\t" * level + "\t".join(fields).rstrip())


with zipfile.ZipFile(source / "cities15000.zip") as archive:
    cities = [s.split("\t") for s in archive.read("cities15000.txt").decode().splitlines()]
with (source / "admin1CodesASCII.txt").open(encoding="utf8") as f:
    regions = {s[0]: s[1] for s in csv.reader(f, delimiter="\t")}
with (source / "ok_geo.csv").open(encoding="utf-8-sig") as f:
    points = {r["id"]: r["geo"].split()[::-1] for r in csv.DictReader(f)}
areas = defaultdict(list)
with (source / "ok_data_level3.csv").open(encoding="utf-8-sig") as f:
    for row in csv.DictReader(f):
        areas[row["pid"]].append(row)


def aliases(row):
    words = row["pinyin"].split()
    return [row["pinyin"], "".join(w[0] for w in words)]


emit(0, "中国", ["China", "CN", "zhongguo"])
for province in areas["0"]:
    code = province["id"]
    if code not in points:
        continue
    direct = code in ("11", "12", "31", "50", "81", "82")
    extra = {"81": ["Hong Kong"], "82": ["Macau", "Macao"]}.get(code, [])
    emit(1, province["ext_name"], aliases(province) + extra, points[code] if direct else None)
    if code == "71":
        # AreaCity does not have points for these cities.
        for r in sorted((c for c in cities if c[8] == "TW"), key=lambda c: -int(c[14])):
            names = {"Taipei": "台北市", "Kaohsiung": "高雄市", "Tainan": "台南市",
                     "Taichung": "台中市", "Hsinchu": "新竹市", "Keelung": "基隆市",
                     "Taoyuan": "桃园市", "New Taipei City": "新北市"}
            emit(2, names.get(r[2], r[1]), [r[2]], r[4:6])
        continue
    for city in areas[code]:
        if not direct:
            emit(2, city["ext_name"], aliases(city), points[city["id"]])
        for district in areas[city["id"]]:
            if district["ext_name"] != city["ext_name"]:
                parent = province if direct else city
                keys = aliases(district) + [parent["name"] + district["ext_name"],
                                            parent["ext_name"] + district["ext_name"]]
                emit(2 if direct else 3, district["ext_name"], keys, points[district["id"]])

world = defaultdict(lambda: defaultdict(list))
for r in cities:
    if r[8] not in {"CN", "TW", "MO", "HK"}:
        region = regions.get(r[8] + "." + r[10], "其他地区")
        world[r[8]][region].append(r)
script = """
const zh = new Intl.DisplayNames('zh-Hans', {type:'region'});
const en = new Intl.DisplayNames('en', {type:'region'});
console.log(JSON.stringify(JSON.parse(process.argv[1]).map(c=>[c,zh.of(c),en.of(c)])));
"""
countries = json.loads(subprocess.check_output(["node", "-e", script, json.dumps(sorted(world))]))
first = ["US", "JP", "KR", "GB", "CA", "AU", "SG", "FR", "DE", "NZ", "MY", "TH"]
for code, name, english in sorted(countries, key=lambda c: first.index(c[0]) if c[0] in first else 100):
    emit(0, name, [code, english])
    group = world[code]
    for region, rows in sorted(group.items()):
        if len(group) > 1:
            emit(1, region, [])
        for r in sorted(rows, key=lambda r: -int(r[14])):
            chinese = [v for v in r[3].split(",") if re.fullmatch(r"[\u4e00-\u9fff]+", v)]
            if r[0] == "5128581":
                chinese += ["纽约", "纽约市"]
            emit(2 if len(group) > 1 else 1, r[1], [r[2], *chinese], r[4:6])
target.write_bytes(("\n".join(lines) + "\n").encode())
