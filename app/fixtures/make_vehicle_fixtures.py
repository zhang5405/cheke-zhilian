# -*- coding: utf-8 -*-
"""生成车源页做端到端测试用的虚构车单：一份 Excel、一份 GBK 编码的 CSV，内容一样。

全是编的车。和 make_fixtures.py 分开，因为这个不用跑引擎，只要装了 openpyxl：

    python make_vehicle_fixtures.py

产出（都在这个目录下）：
    vehicles.xlsx       两个工作表：第一个是车单，第二个是说明（导入时不该被读到）
    vehicles-gbk.csv    同一份车单，Excel 在中文 Windows 上「另存为 CSV」的常见编码
"""
import os
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.stdout.reconfigure(encoding="utf-8")

from openpyxl import Workbook

ROWS = [
    ["车源描述", "上牌年份", "表显里程", "报价(万)", "颜色", "备注"],
    ["2020款 丰田 凯美瑞 2.0G 豪华版", "2020", "4.1万", 9, "白", "一手车 可分期"],
    ["哈弗H6 2021款 1.5T 自动豪华型 七座", "2021", "56000", 7.8, "白", "后排能放平，能装"],
    ["本田 飞度 2018款 1.5 CVT", "2018", "7.3万", 5.2, "蓝", "省油好停车"],
    ["大众 帕萨特 2022款 330TSI", "2022", "2.8万", None, "黑", "价格面议"],
    ["别克 GL8 2017款 25S 豪华型", "2017", "9.8万", 11, "黑", ""],
    # 和第一行是同一台车：导入时该被认成重复
    ["凯美瑞 2020款 2.0G", "2020", "4.1万", 9, "白", "和第一行是同一台车"],
]

wb = Workbook()
ws = wb.active
ws.title = "本周车单"
for row in ROWS:
    ws.append(row)
notes = wb.create_sheet("说明")
notes.append(["这是第二个工作表，导入时不该被读到"])
wb.save(os.path.join(HERE, "vehicles.xlsx"))

csv_text = "\r\n".join(",".join("" if c is None else str(c) for c in row) for row in ROWS) + "\r\n"
with open(os.path.join(HERE, "vehicles-gbk.csv"), "w", encoding="gb18030", newline="") as f:
    f.write(csv_text)

print("vehicles.xlsx、vehicles-gbk.csv：%d 行车单（含表头）" % len(ROWS))
