//! 把车单上各种各样的写法，认成统一的字段。车单没有固定格式，全靠这里。
//!
//! 表格导入和模型认车，最后都要过一遍这些函数，存进库的才是整齐的：
//! 「12万8」「128000」「12.8万」都是 12.8 万元；「越野」「suv」都是 SUV；「19年」「19款」都是 2019。

use serde::{Deserialize, Serialize};

/// 一台车的字段。新建时没有 id
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct VehicleInput {
    /// 一句话标题，如「2019款 丰田 凯美瑞 2.0 白」
    pub title: String,
    pub brand: String,
    pub model: String,
    /// 年款，如 2019
    pub year: Option<i64>,
    /// 公里
    pub mileage: Option<i64>,
    /// 万元
    pub price: Option<f64>,
    /// 轿车、SUV、MPV、面包车、皮卡、跑车
    pub body_type: String,
    /// 自动、手动
    pub transmission: String,
    /// 排量，升
    pub displacement: Option<f64>,
    pub color: String,
    pub license_city: String,
    /// 卖点，顿号分隔
    pub highlights: String,
    pub description: String,
    /// active 在售、sold 已售
    pub status: String,
}

/// 中文数字用到的字
const NUMERAL_CHARS: &str = "零一二两三四五六七八九十百千";

/// 什么都认不出来的时候，车的标题叫这个
pub const UNNAMED: &str = "未命名车源";

/// 常见车身类型的写法 → 统一的叫法。先认长的、特殊的，再认一般的
const BODY_TYPES: [(&str, &str); 14] = [
    ("面包", "面包车"),
    ("微面", "面包车"),
    ("mpv", "MPV"),
    ("商务车", "MPV"),
    ("商务", "MPV"),
    ("suv", "SUV"),
    ("越野车", "SUV"),
    ("越野", "SUV"),
    ("皮卡", "皮卡"),
    ("敞篷", "跑车"),
    ("跑车", "跑车"),
    ("三厢", "轿车"),
    ("两厢", "轿车"),
    ("轿车", "轿车"),
];

/// 单独成词才算颜色，免得把「红旗」认成红色
const COLORS: [&str; 14] =
    ["白", "黑", "银", "灰", "红", "蓝", "棕", "绿", "黄", "紫", "橙", "金", "咖啡", "香槟"];

/// 常见品牌：中文名，后面是别名（都小写）。别名只收三个字母以上的英文，免得误认
const BRANDS: &[&[&str]] = &[
    &["奥迪", "audi"],
    &["宝马", "bmw"],
    &["奔驰", "benz", "mercedes"],
    &["大众", "volkswagen"],
    &["丰田", "toyota"],
    &["本田", "honda"],
    &["日产", "nissan"],
    &["别克", "buick"],
    &["福特", "ford"],
    &["现代", "hyundai"],
    &["起亚", "kia"],
    &["雪佛兰", "chevrolet"],
    &["马自达", "mazda"],
    &["沃尔沃", "volvo"],
    &["凯迪拉克", "cadillac"],
    &["雷克萨斯", "lexus"],
    &["林肯", "lincoln"],
    &["路虎", "land rover"],
    &["捷豹", "jaguar"],
    &["保时捷", "porsche"],
    &["特斯拉", "tesla"],
    &["吉利", "geely"],
    &["比亚迪", "byd"],
    &["哈弗", "haval"],
    &["长城"],
    &["长安"],
    &["奇瑞", "chery"],
    &["五菱", "wuling"],
    &["宝骏"],
    &["荣威", "roewe"],
    &["名爵"],
    &["传祺"],
    &["领克", "lynk"],
    &["理想"],
    &["蔚来", "nio"],
    &["小鹏", "xpeng"],
    &["零跑"],
    &["哪吒"],
    &["极氪", "zeekr"],
    &["问界"],
    &["埃安", "aion"],
    &["坦克"],
    &["捷途"],
    &["启辰"],
    &["斯柯达", "skoda"],
    &["三菱", "mitsubishi"],
    &["铃木", "suzuki"],
    &["斯巴鲁", "subaru"],
    &["标致", "peugeot"],
    &["雪铁龙", "citroen"],
    &["雷诺", "renault"],
    &["红旗"],
    &["江淮"],
    &["东南"],
    &["众泰"],
    &["海马"],
    &["北汽"],
    &["小米"],
    &["捷达"],
    &["欧拉"],
    &["魏牌"],
];

/// 常见车型和它属于哪个品牌。从标题、描述里把车型挑出来，顺带知道品牌。
/// 比对的时候两边都转小写，所以英文名字照平常的写法写
const MODELS: &[(&str, &str)] = &[
    ("A4L", "奥迪"), ("A6L", "奥迪"), ("Q5L", "奥迪"), ("Q3", "奥迪"), ("A3", "奥迪"), ("Q7", "奥迪"),
    ("A4", "奥迪"), ("A6", "奥迪"), ("Q5", "奥迪"),
    ("3系", "宝马"), ("5系", "宝马"), ("7系", "宝马"), ("X1", "宝马"), ("X3", "宝马"), ("X5", "宝马"),
    ("1系", "宝马"), ("X7", "宝马"),
    ("C级", "奔驰"), ("E级", "奔驰"), ("S级", "奔驰"), ("GLC", "奔驰"), ("GLA", "奔驰"), ("GLB", "奔驰"),
    ("GLE", "奔驰"), ("GLK", "奔驰"),
    ("凯美瑞", "丰田"), ("卡罗拉", "丰田"), ("汉兰达", "丰田"), ("RAV4", "丰田"), ("荣放", "丰田"),
    ("雷凌", "丰田"), ("威驰", "丰田"), ("亚洲龙", "丰田"), ("凌放", "丰田"), ("锋兰达", "丰田"),
    ("雅阁", "本田"), ("思域", "本田"), ("飞度", "本田"), ("缤智", "本田"), ("皓影", "本田"),
    ("CR-V", "本田"), ("CRV", "本田"), ("型格", "本田"), ("思铂睿", "本田"), ("INSPIRE", "本田"),
    ("冠道", "本田"), ("UR-V", "本田"), ("奥德赛", "本田"), ("艾力绅", "本田"),
    ("轩逸", "日产"), ("天籁", "日产"), ("骐达", "日产"), ("逍客", "日产"), ("奇骏", "日产"),
    ("朗逸", "大众"), ("速腾", "大众"), ("帕萨特", "大众"), ("迈腾", "大众"), ("宝来", "大众"),
    ("桑塔纳", "大众"), ("途观", "大众"), ("途昂", "大众"), ("探岳", "大众"), ("Polo", "大众"),
    ("高尔夫", "大众"), ("凌渡", "大众"),
    ("福克斯", "福特"), ("蒙迪欧", "福特"), ("翼虎", "福特"), ("锐界", "福特"),
    ("科鲁兹", "雪佛兰"), ("赛欧", "雪佛兰"), ("迈锐宝", "雪佛兰"), ("科沃兹", "雪佛兰"),
    ("英朗", "别克"), ("君威", "别克"), ("君越", "别克"), ("凯越", "别克"), ("GL8", "别克"),
    ("威朗", "别克"), ("昂科威", "别克"),
    ("伊兰特", "现代"), ("朗动", "现代"), ("途胜", "现代"), ("IX35", "现代"), ("索纳塔", "现代"),
    ("智跑", "起亚"), ("KX3", "起亚"), ("KX5", "起亚"), ("傲跑", "起亚"), ("福瑞迪", "起亚"),
    ("昂克赛拉", "马自达"), ("阿特兹", "马自达"), ("CX-4", "马自达"), ("CX-5", "马自达"),
    ("XC60", "沃尔沃"), ("XC90", "沃尔沃"), ("S60", "沃尔沃"), ("S90", "沃尔沃"),
    ("XT4", "凯迪拉克"), ("XT5", "凯迪拉克"), ("XT6", "凯迪拉克"), ("CT5", "凯迪拉克"), ("CT4", "凯迪拉克"),
    ("ES", "雷克萨斯"), ("RX", "雷克萨斯"), ("NX", "雷克萨斯"),
    ("揽胜", "路虎"), ("发现", "路虎"), ("神行者", "路虎"),
    ("卡宴", "保时捷"), ("Macan", "保时捷"), ("帕拉梅拉", "保时捷"),
    ("Model 3", "特斯拉"), ("Model Y", "特斯拉"), ("Model S", "特斯拉"),
    ("帝豪", "吉利"), ("博越", "吉利"), ("缤越", "吉利"), ("远景", "吉利"), ("星越", "吉利"),
    ("秦PLUS", "比亚迪"), ("宋PLUS", "比亚迪"), ("海豚", "比亚迪"), ("海豹", "比亚迪"), ("海鸥", "比亚迪"),
    ("驱逐舰", "比亚迪"), ("元PLUS", "比亚迪"), ("宋PRO", "比亚迪"), ("汉EV", "比亚迪"), ("唐DM", "比亚迪"),
    ("哈弗H6", "哈弗"), ("大狗", "哈弗"),
    ("CS75", "长安"), ("CS55", "长安"), ("CS35", "长安"), ("逸动", "长安"), ("UNI-V", "长安"),
    ("UNI-K", "长安"), ("深蓝", "长安"),
    ("瑞虎", "奇瑞"), ("艾瑞泽", "奇瑞"), ("星途", "奇瑞"),
    ("宏光", "五菱"), ("凯捷", "五菱"), ("星辰", "五菱"),
    ("RX5", "荣威"), ("RX8", "荣威"), ("EI5", "荣威"),
    ("GS4", "传祺"), ("GS8", "传祺"), ("M8", "传祺"), ("M6", "传祺"), ("影豹", "传祺"), ("EMPOW", "传祺"),
    ("领克01", "领克"), ("领克03", "领克"), ("领克05", "领克"), ("领克06", "领克"),
    ("理想ONE", "理想"), ("理想L7", "理想"), ("理想L8", "理想"), ("理想L9", "理想"),
    ("蔚来ES6", "蔚来"), ("ES6", "蔚来"), ("ES8", "蔚来"), ("ET5", "蔚来"),
    ("小鹏P7", "小鹏"), ("P7", "小鹏"), ("P5", "小鹏"), ("G9", "小鹏"),
    ("极氪001", "极氪"), ("问界M5", "问界"), ("问界M7", "问界"),
    ("坦克300", "坦克"), ("坦克500", "坦克"),
    ("捷途X70", "捷途"), ("捷途X90", "捷途"),
    ("明锐", "斯柯达"), ("速派", "斯柯达"), ("柯迪亚克", "斯柯达"),
    ("帕杰罗", "三菱"), ("欧蓝德", "三菱"), ("劲炫", "三菱"), ("翼神", "三菱"),
    ("雨燕", "铃木"), ("维特拉", "铃木"),
    ("森林人", "斯巴鲁"), ("傲虎", "斯巴鲁"), ("XV", "斯巴鲁"),
    ("308", "标致"), ("408", "标致"), ("508", "标致"),
    ("天逸", "雪铁龙"), ("C3-XR", "雪铁龙"), ("C5", "雪铁龙"), ("C6", "雪铁龙"),
    ("科雷傲", "雷诺"), ("卡缤", "雷诺"),
    ("红旗H5", "红旗"), ("红旗HS5", "红旗"), ("红旗HS7", "红旗"),
    ("福美来", "海马"), ("BJ40", "北汽"), ("BJ80", "北汽"), ("EU5", "北汽"), ("瑞风", "江淮"),
    ("好猫", "欧拉"), ("黑猫", "欧拉"), ("白猫", "欧拉"),
    ("玛奇朵", "魏牌"), ("拿铁", "魏牌"), ("摩卡", "魏牌"), ("蓝山", "魏牌"),
    ("小米SU7", "小米"), ("SU7", "小米"),
    ("VA3", "捷达"), ("VS5", "捷达"), ("VS7", "捷达"), ("捷达", "捷达"),
];

/// 一串数字在文字里的位置（字节下标，数字都是 ASCII，切起来安全）
#[derive(Debug, Clone, Copy)]
struct Num {
    value: f64,
    start: usize,
    end: usize,
}

/// 文字里所有的数字。允许千分位的逗号和小数点
fn numbers(text: &str) -> Vec<Num> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if !bytes[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        // 紧跟在字母或数字后面的不算单独的数：「A4L」里的 4、「Model3」里的 3
        if i > 0 && bytes[i - 1].is_ascii_alphanumeric() {
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            continue;
        }
        let start = i;
        let mut digits = String::new();
        let mut j = i;
        while j < bytes.len() {
            let c = bytes[j] as char;
            let last_is_digit = digits.chars().last().is_some_and(|d| d.is_ascii_digit());
            if c.is_ascii_digit() {
                digits.push(c);
            } else if c == '.' && last_is_digit && !digits.contains('.') {
                digits.push(c);
            } else if c == ',' && last_is_digit && bytes.get(j + 1).is_some_and(|b| b.is_ascii_digit()) {
                // 千分位，跳过
            } else {
                break;
            }
            j += 1;
        }
        let cleaned = digits.trim_end_matches('.').to_string();
        if let Ok(value) = cleaned.parse::<f64>() {
            found.push(Num { value, start, end: j });
        }
        i = j;
    }
    found
}

/// 中文数字，认到千为止：「十二」= 12，「八」= 8，「二十」= 20，「十五」= 15
fn chinese_number(text: &str) -> Option<f64> {
    let digit = |c: char| match c {
        '零' => Some(0.0),
        '一' => Some(1.0),
        '二' | '两' => Some(2.0),
        '三' => Some(3.0),
        '四' => Some(4.0),
        '五' => Some(5.0),
        '六' => Some(6.0),
        '七' => Some(7.0),
        '八' => Some(8.0),
        '九' => Some(9.0),
        _ => None,
    };
    let mut total = 0.0;
    let mut current = 0.0;
    let mut saw_any = false;
    for c in text.chars() {
        if let Some(d) = digit(c) {
            current = current * 10.0 + d;
        } else if c == '十' {
            total += if current == 0.0 { 10.0 } else { current * 10.0 };
            current = 0.0;
        } else if c == '百' {
            total += if current == 0.0 { 100.0 } else { current * 100.0 };
            current = 0.0;
        } else if c == '千' {
            total += if current == 0.0 { 1000.0 } else { current * 1000.0 };
            current = 0.0;
        } else {
            break;
        }
        saw_any = true;
    }
    saw_any.then_some(total + current)
}

/// 「万」前面紧挨着的那个数。可以是阿拉伯数字，也可以是中文数字
fn amount_before_unit(head: &str) -> Option<f64> {
    let trimmed = head.trim_end();
    if let Some(n) = numbers(trimmed).last() {
        if n.end == trimmed.len() {
            return Some(n.value);
        }
    }
    let tail: String = trimmed.chars().rev().take_while(|c| NUMERAL_CHARS.contains(*c)).collect::<Vec<_>>().into_iter().rev().collect();
    chinese_number(&tail)
}

/// 单位后面跟着的零头（以万为单位）：「12万8」「12万8000」「12万5千」都是 0.8、0.8、0.5 万
fn fraction_after_unit(tail: &str) -> Option<f64> {
    let tail = tail.trim_start();
    if let Some(n) = numbers(tail).first() {
        if n.start == 0 {
            let digits = tail[..n.end].len();
            return Some(if digits == 1 { n.value / 10.0 } else { n.value / 10_000.0 });
        }
    }
    let numerals: String = tail.chars().take_while(|c| NUMERAL_CHARS.contains(*c)).collect();
    if numerals.is_empty() {
        return None;
    }
    let value = chinese_number(&numerals)?;
    if numerals.contains('千') || numerals.contains('百') {
        return Some(value / 10_000.0);
    }
    // 「三万五」「六万五公里」：单独一个数字就是零点几
    if numerals.chars().count() == 1 && value < 10.0 {
        return Some(value / 10.0);
    }
    None
}

/// 单位字在文字里的位置和它自己有几个字节
fn find_unit(text: &str, predicate: impl Fn(char) -> bool) -> Option<(usize, usize)> {
    let at = text.find(predicate)?;
    Some((at, text[at..].chars().next().map_or(1, char::len_utf8)))
}

fn good_price(value: f64) -> Option<f64> {
    (value > 0.0 && value < 10_000.0).then_some((value * 100.0).round() / 100.0)
}

fn good_mileage(value: f64) -> Option<i64> {
    (value > 0.0 && value < 3_000_000.0).then_some(value.round() as i64)
}

/// 价格认成万元。「12万8」「128000」「12.8万」「12.8」都是 12.8。
/// `wan_hint`：表头里写明了这一列是「万」（比如「价格(万)」），那光秃秃的数字就按万算
pub fn parse_price(text: &str, wan_hint: bool) -> Option<f64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Some((at, width)) = find_unit(text, |c| c == '万') {
        let value = amount_before_unit(&text[..at])?;
        return good_price(value + fraction_after_unit(&text[at + width..]).unwrap_or(0.0));
    }
    let found = numbers(text);
    let n = *found.first()?;
    let after = text[n.end..].trim_start();
    // 写的是元：数字很大，或者后面跟着「元」
    let in_yuan = !wan_hint && (n.value >= 1000.0 || after.starts_with('元'));
    good_price(if in_yuan { n.value / 10_000.0 } else { n.value })
}

/// 里程认成公里。「6万公里」「6w」「60000」「6.5万」都是 6 万多公里
pub fn parse_mileage(text: &str, wan_hint: bool) -> Option<i64> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if let Some((at, width)) = find_unit(text, |c| c == '万' || c == 'w' || c == 'W') {
        let value = amount_before_unit(&text[..at])?;
        let km = (value + fraction_after_unit(&text[at + width..]).unwrap_or(0.0)) * 10_000.0;
        return good_mileage(km);
    }
    let value = numbers(text).first()?.value;
    // 不带单位的小数字（「6」「60」）按万公里算：没有人会填「6 公里」
    good_mileage(if wan_hint || value < 1000.0 { value * 10_000.0 } else { value })
}

/// 年款认成四位数。「2019」「19年」「19款」都是 2019
pub fn parse_year(text: &str) -> Option<i64> {
    let value = numbers(text.trim()).first()?.value;
    if (1990.0..=2100.0).contains(&value) {
        return Some(value as i64);
    }
    if value < 100.0 {
        // 两位的年款：80 以上算上世纪，其余算这个世纪
        return Some(if value >= 80.0 { 1900.0 + value } else { 2000.0 + value } as i64);
    }
    None
}

/// 排量认成升。「1.5T」「2.0L」「排量1.5」「1.5」都是 1.5
pub fn parse_displacement(text: &str) -> Option<f64> {
    let text = text.trim();
    for n in numbers(text) {
        let after = text[n.end..].trim_start();
        let before = text[..n.start].trim_end();
        let looks_small = n.value.fract() != 0.0 || n.value < 10.0;
        let has_unit = after.starts_with(['T', 't', 'L', 'l', '升']) || before.ends_with("排量");
        let whole_cell = n.start == 0 && after.is_empty();
        if (looks_small && has_unit) || (whole_cell && (0.5..=9.0).contains(&n.value)) {
            return Some((n.value * 100.0).round() / 100.0);
        }
    }
    None
}

/// 各种车身类型的写法 → 统一的叫法。认不出来就原样留着，别丢信息
pub fn normalize_body(text: &str) -> String {
    let text = text.trim();
    if text.is_empty() {
        return String::new();
    }
    body_in(text).map(str::to_string).unwrap_or_else(|| text.chars().take(10).collect())
}

/// 一段话里认得出的车身类型：「SUV」「越野车」「城市SUV 5座」都算 SUV。
/// 认不出返回 None——「紧凑型」这种说不准的不猜
pub fn body_in(text: &str) -> Option<&'static str> {
    let lower = text.to_lowercase();
    BODY_TYPES.iter().find(|(alias, _)| lower.contains(alias)).map(|(_, canonical)| *canonical)
}

/// 变速箱的写法 → 自动、手动。认不出来原样留着
pub fn normalize_transmission(text: &str) -> String {
    let text = text.trim();
    let lower = text.to_lowercase();
    if lower.is_empty() {
        return String::new();
    }
    let automatic = ["手自一体", "自动", "无级", "cvt", "双离合", "dct", "湿式", "干式", "at"];
    let manual = ["手动", "mt"];
    if automatic.iter().any(|k| lower.contains(k)) {
        "自动".into()
    } else if manual.iter().any(|k| lower.contains(k)) {
        "手动".into()
    } else {
        text.to_string()
    }
}

/// 把一格颜色认成一个词：「珍珠白」→ 白，「香槟色」→ 香槟
pub fn normalize_color(text: &str) -> String {
    let text = text.trim();
    if text.is_empty() {
        return String::new();
    }
    let hit = COLORS.iter().copied().find(|c| text.contains(c));
    hit.map(|c| c.to_string()).unwrap_or_else(|| text.chars().take(6).collect())
}

/// 从一段介绍里认出颜色。要单独成词才算，「红旗H5」不会被认成红色
pub fn find_color_in(text: &str) -> Option<&'static str> {
    for token in text.split(|c: char| c.is_whitespace() || "，,、/|·-()（）".contains(c)) {
        for color in COLORS.iter().copied() {
            if token == color {
                return Some(color);
            }
            // 「象牙白」「珍珠白色」：颜色（可带「色」字）前面最多带两个字
            for suffix in [format!("{color}色"), color.to_string()] {
                if let Some(prefix) = token.strip_suffix(suffix.as_str()) {
                    if prefix.chars().count() <= 2 {
                        return Some(color);
                    }
                }
            }
        }
    }
    None
}

/// 一个名字在文字里的位置。英文名字和纯数字要单独成词才算：
/// 「A4L时尚型」里的 A4L 算，但「Tesla」里的 es 不算雷克萨斯 ES，「40800」里的 408 也不算标致 408
fn find_name(text: &str, name: &str) -> Option<usize> {
    let plain = name.chars().all(|c| !c.is_ascii());
    if plain {
        return text.find(name);
    }
    let boundary = |c: Option<char>| !c.is_some_and(|c| c.is_ascii_alphanumeric());
    text.match_indices(name).find_map(|(at, _)| {
        let before = text[..at].chars().next_back();
        let after = text[at + name.len()..].chars().next();
        (boundary(before) && boundary(after)).then_some(at)
    })
}

/// 文字里出现的品牌，取出现得最早的那个
pub fn find_brand(text: &str) -> Option<&'static str> {
    let lower = text.to_lowercase();
    let mut best: Option<(usize, usize, &'static str)> = None;
    for group in BRANDS {
        let name = group[0];
        for alias in *group {
            if let Some(at) = find_name(&lower, alias) {
                let len = alias.len();
                let better = match best {
                    Some((at_best, len_best, _)) => at < at_best || (at == at_best && len > len_best),
                    None => true,
                };
                if better {
                    best = Some((at, len, name));
                }
            }
        }
    }
    best.map(|(_, _, name)| name)
}

/// 文字里出现的车型和它属于哪个品牌，取出现得最早、名字最长的那个
pub fn find_model(text: &str) -> Option<(&'static str, &'static str)> {
    let lower = text.to_lowercase();
    let mut best: Option<(usize, usize, &'static str, &'static str)> = None;
    for (model, brand) in MODELS {
        if let Some(at) = find_name(&lower, &model.to_lowercase()) {
            let len = model.len();
            let better = match best {
                Some((at_best, len_best, _, _)) => at < at_best || (at == at_best && len > len_best),
                None => true,
            };
            if better {
                best = Some((at, len, model, brand));
            }
        }
    }
    best.map(|(_, _, model, brand)| (model, brand))
}

/// 表头里有没有写明单位是「万」：「价格(万)」「里程（万公里）」
pub fn header_says_wan(header: &str) -> bool {
    header.contains('万')
}

/// 一段介绍里的年款：「2020款」「19年」「19年上牌」这种开头就是数的才算。
/// 四位的年款可以不带「款」字，两位的要带「款」或「年」
pub fn year_in(text: &str) -> Option<i64> {
    text.split(|c: char| c.is_whitespace() || "，,、/|·-()（）".contains(c)).find_map(|token| {
        let digits = token.chars().take_while(|c| c.is_ascii_digit()).collect::<String>();
        let rest = &token[digits.len()..];
        let marked = rest.starts_with(['款', '年']);
        match (digits.len(), marked || rest.is_empty()) {
            (4, true) => parse_year(&digits),
            (2, true) if marked => parse_year(&digits),
            _ => None,
        }
    })
}

/// 一段话按空格和标点切成一个个词
fn words_of(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || "，,、/|·-()（）".contains(c))
}

/// 词开头的数字，和数字后面剩下的部分
fn leading_number(token: &str) -> Option<(f64, &str)> {
    let digits = token.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect::<String>();
    let value = digits.trim_end_matches('.').parse().ok()?;
    Some((value, &token[digits.len()..]))
}

/// 一段介绍里的里程：「6万公里」「6.5万公里」「公里数3万」「60000公里」
pub fn mileage_in(text: &str) -> Option<i64> {
    for (at, unit) in text.match_indices(['万', 'w', 'W']) {
        let head = &text[..at];
        let tail = text[at + unit.len()..].trim_start();
        // 「公里数3万」：数字紧跟着「公里」写在前面的也是里程。「60000公里 12.8万」中间隔了空格，不算
        let before = head.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || NUMERAL_CHARS.contains(c));
        let after_km = (before.ends_with("公里") || before.ends_with("公里数")) && !before.ends_with(char::is_whitespace);
        if !(tail.starts_with("公里") || tail.to_lowercase().starts_with("km") || after_km) {
            continue;
        }
        let Some(value) = amount_before_unit(head) else { continue };
        return good_mileage((value + fraction_after_unit(tail).unwrap_or(0.0)) * 10_000.0);
    }
    // 「60000公里」：光有数字不带「万」的，后面必须跟着「公里」才算
    words_of(text).find_map(|token| {
        let (value, rest) = leading_number(token)?;
        (rest.starts_with("公里") || rest.to_lowercase().starts_with("km")).then_some(value)
    })
    .and_then(good_mileage)
}

/// 一段介绍里的价格：「9.5万」「12万8」。「万」后面跟着「公里」的是里程，不算；
/// 「首付1万」这种也不是车价
pub fn price_in(text: &str) -> Option<f64> {
    for (at, _) in text.match_indices('万') {
        let head = &text[..at];
        let tail = text[at + '万'.len_utf8()..].trim_start();
        // 数字前面的词：这笔钱是不是车价
        let words = head.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || NUMERAL_CHARS.contains(c));
        if tail.starts_with("公里") || tail.starts_with(['年', '个', '事', '能', '上'])
            || ["首付", "定金", "订金", "押金", "礼", "优惠", "降", "补"].iter().any(|w| words.ends_with(w))
        {
            continue;
        }
        let Some(value) = amount_before_unit(head) else { continue };
        // 「12万8」的 8 是零头；「12.8万 6万公里」的 6 是另一个数，不是零头
        let fraction = match leading_number(tail) {
            Some((_, rest)) if rest.starts_with(['万', 'w', 'W', '公', '年', '个', '月', '天']) => 0.0,
            _ => fraction_after_unit(tail).unwrap_or(0.0),
        };
        if let Some(price) = good_price(value + fraction) {
            return Some(price);
        }
    }
    // 「128000元」：写成元的
    words_of(text)
        .find_map(|token| {
            let (value, rest) = leading_number(token.strip_prefix("¥").or_else(|| token.strip_prefix('￥')).unwrap_or(token))?;
            (value >= 1000.0 && rest.starts_with(['元', '块'])).then_some(value / 10_000.0)
        })
        .and_then(good_price)
}

/// 没有标题的话，用年款、品牌、车型、排量、颜色拼一个
pub fn compose_title(v: &VehicleInput) -> String {
    // 排量写成「2.0」，不写成「2」
    let displacement = v.displacement.map(|d| format!("{d:.1}")).unwrap_or_default();
    let parts: Vec<String> = [
        v.year.map(|y| format!("{y}款")),
        Some(v.brand.clone()),
        Some(v.model.clone()),
        Some(displacement),
        Some(v.color.clone()),
    ]
    .into_iter()
    .flatten()
    .filter(|p| !p.is_empty())
    .collect();
    if parts.is_empty() {
        let fallback: String = v.description.chars().take(30).collect();
        return if fallback.is_empty() { UNNAMED.into() } else { fallback };
    }
    parts.join(" ")
}

impl VehicleInput {
    /// 所有的项都是空的
    pub fn is_blank(&self) -> bool {
        self.title.trim().is_empty()
            && self.brand.trim().is_empty()
            && self.model.trim().is_empty()
            && self.year.is_none()
            && self.mileage.is_none()
            && self.price.is_none()
            && self.body_type.trim().is_empty()
            && self.transmission.trim().is_empty()
            && self.displacement.is_none()
            && self.color.trim().is_empty()
            && self.license_city.trim().is_empty()
            && self.highlights.trim().is_empty()
            && self.description.trim().is_empty()
    }

    /// 认一遍：去空格，把各种写法归成统一的叫法，
    /// 缺的品牌、车型、车身类型、颜色、标题从别的字段里补
    pub fn tidy(&mut self) {
        self.title = self.title.trim().to_string();
        self.model = self.model.trim().to_string();
        self.brand = if self.brand.trim().is_empty() {
            String::new()
        } else {
            find_brand(&self.brand).map(str::to_string).unwrap_or_else(|| self.brand.trim().to_string())
        };
        self.body_type = normalize_body(&self.body_type);
        self.transmission = normalize_transmission(&self.transmission);
        self.color = normalize_color(&self.color);
        self.license_city = self.license_city.trim().to_string();
        self.highlights = self.highlights.trim().to_string();
        self.description = self.description.trim().to_string();
        self.year = self.year.filter(|y| (1990..=2100).contains(y));
        self.mileage = self.mileage.filter(|m| *m > 0);
        self.price = self.price.filter(|p| *p > 0.0 && *p < 10_000.0);
        self.displacement = self.displacement.filter(|d| *d > 0.0 && *d < 10.0);
        if self.status != "sold" {
            self.status = "active".into();
        }

        // 标题和描述是自由发挥的地方，缺的东西尽量从里面找
        let haystack = format!("{} {} {}", self.title, self.model, self.description);
        if let Some((model, brand)) = find_model(&haystack) {
            if self.brand.is_empty() {
                self.brand = brand.to_string();
            }
            if self.model.is_empty() {
                self.model = model.to_string();
            }
        }
        if self.brand.is_empty() {
            self.brand = find_brand(&haystack).unwrap_or_default().to_string();
        }
        // 「奥迪A4L」「丰田凯美瑞」这种把品牌写在一起的：车型从品牌后面摘出来。
        // 「凯美瑞 2.0G 豪华版」后面还带着别的，就原样留着
        if !self.model.is_empty() {
            if let Some((model, _)) = find_model(&self.model) {
                let rest = self.model.to_lowercase().replace(&model.to_lowercase(), "");
                let rest = rest.trim();
                let only_brand = rest.is_empty() || find_brand(rest).is_some_and(|b| b == self.brand);
                if only_brand {
                    self.model = model.to_string();
                }
            }
        }
        // 标题里只认认得出的：「2019款 丰田 卡罗拉」里没说车身类型，就留空
        if self.body_type.is_empty() {
            self.body_type = body_in(&haystack).map(str::to_string).unwrap_or_default();
        }
        if self.color.is_empty() {
            self.color = find_color_in(&haystack).map(str::to_string).unwrap_or_default();
        }
        // 「1.4T」「2.0L」这种带单位的才算，年款、里程不会被当成排量
        if self.displacement.is_none() {
            self.displacement = parse_displacement(&haystack);
        }
        // 年款、里程、价格没填的，也从介绍里找。只填空的，填过的不动
        if self.year.is_none() {
            self.year = year_in(&haystack);
        }
        if self.mileage.is_none() {
            self.mileage = mileage_in(&haystack);
        }
        if self.price.is_none() {
            self.price = price_in(&haystack);
        }
        if self.title.is_empty() {
            self.title = compose_title(self);
        }
    }

    /// 用来认「同一台车」的记号：品牌、车型、年款、里程、价格、颜色拼起来
    pub fn fingerprint(&self) -> String {
        [
            Some(self.brand.trim().to_lowercase()),
            Some(self.model.trim().to_lowercase()),
            self.year.map(|y| y.to_string()),
            self.mileage.map(|m| m.to_string()),
            self.price.map(|p| format!("{p:.2}")),
            Some(self.color.trim().to_string()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join("|")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prices_in_any_writing_become_wan() {
        for (text, want) in [
            ("12.8万", 12.8), ("12万8", 12.8), ("12万8000", 12.8), ("12万5千", 12.5), ("128000", 12.8),
            ("128,000元", 12.8), ("12.8", 12.8), (" 7.5万 ", 7.5), ("八万", 8.0), ("十二万", 12.0),
            ("20万", 20.0), ("三万五", 3.5), ("10万元", 10.0), ("三万五千", 3.5), ("两万八", 2.8),
        ] {
            assert_eq!(parse_price(text, false), Some(want), "「{text}」应该认成 {want} 万");
        }
        assert_eq!(parse_price("3.5", true), Some(3.5), "表头写了「万」，3.5 就是 3.5 万");
        assert_eq!(parse_price("3500", true), Some(3500.0), "表头写了「万」，3500 是 3500 万（离谱但照算）");
        assert_eq!(parse_price("", false), None);
        assert_eq!(parse_price("面议", false), None);
    }

    #[test]
    fn mileage_becomes_kilometres() {
        for (text, want) in [
            ("6万公里", 60_000), ("6w", 60_000), ("60000", 60_000), ("6.5万", 65_000), ("6万5", 65_000),
            ("六万公里", 60_000), ("12.5万km", 125_000), ("85000km", 85_000), ("6", 60_000),
            ("六万五公里", 65_000), ("三万五千公里", 35_000),
        ] {
            assert_eq!(parse_mileage(text, false), Some(want), "「{text}」应该认成 {want} 公里");
        }
        assert_eq!(parse_mileage("6.8", true), Some(68_000), "表头写了「万公里」");
        assert_eq!(parse_mileage("", false), None);
        assert_eq!(parse_mileage("新车", false), None);
    }

    #[test]
    fn year_and_displacement_are_picked_carefully() {
        assert_eq!(parse_year("2019"), Some(2019));
        assert_eq!(parse_year("19年"), Some(2019));
        assert_eq!(parse_year("19款"), Some(2019));
        assert_eq!(parse_year("08年"), Some(2008));
        assert_eq!(parse_year("2021-05-12"), Some(2021));
        assert_eq!(parse_year("未知"), None);
        assert_eq!(parse_displacement("1.5T"), Some(1.5));
        assert_eq!(parse_displacement("2.0L"), Some(2.0));
        assert_eq!(parse_displacement("排量1.5"), Some(1.5));
        assert_eq!(parse_displacement("1.5"), Some(1.5));
        // 2019 是年款，不是排量
        assert_eq!(parse_displacement("2019款"), None);
        assert_eq!(parse_displacement("60000公里"), None);
        assert_eq!(parse_displacement(""), None);
    }

    #[test]
    fn body_transmission_and_color_are_normalized() {
        assert_eq!(normalize_body("越野车"), "SUV");
        assert_eq!(normalize_body("suv"), "SUV");
        assert_eq!(normalize_body("城市SUV 5座"), "SUV");
        assert_eq!(normalize_body("商务车"), "MPV");
        assert_eq!(normalize_body("三厢轿车"), "轿车");
        assert_eq!(normalize_body("小轿车"), "轿车");
        assert_eq!(normalize_body("紧凑型"), "紧凑型");
        assert_eq!(normalize_body(""), "");
        assert_eq!(normalize_transmission("手自一体"), "自动");
        assert_eq!(normalize_transmission("CVT无级变速"), "自动");
        assert_eq!(normalize_transmission("6挡手动"), "手动");
        assert_eq!(normalize_transmission("MT"), "手动");
        assert_eq!(normalize_transmission("6AT"), "自动");
        assert_eq!(normalize_color("珍珠白"), "白");
        assert_eq!(normalize_color("香槟色"), "香槟");
        assert_eq!(normalize_color("咖啡棕"), "棕");
        assert_eq!(normalize_color(""), "");
    }

    #[test]
    fn brand_model_and_color_are_found_in_free_text() {
        assert_eq!(find_brand("2019款 丰田 凯美瑞"), Some("丰田"));
        assert_eq!(find_brand("奥迪A4L 时尚型"), Some("奥迪"));
    assert_eq!(find_brand("BYD 秦PLUS"), Some("比亚迪"));
        assert_eq!(find_model("Tesla Model 3"), Some(("Model 3", "特斯拉")), "Tesla 里的 es 不算");
        assert_eq!(find_model("标致408 里程40800公里"), Some(("408", "标致")));
        assert_eq!(find_model("宝马3系 320Li"), Some(("3系", "宝马")));
        assert_eq!(find_model("奔驰C级 C260L"), Some(("C级", "奔驰")));
        assert_eq!(find_brand("个人一手车"), None);
        assert_eq!(find_model("奥迪A4L 时尚型"), Some(("A4L", "奥迪")));
        assert_eq!(find_model("奥迪a4l"), Some(("A4L", "奥迪")), "大小写不影响");
        assert_eq!(find_model("2019款 凯美瑞 2.0G 白色"), Some(("凯美瑞", "丰田")));
        assert_eq!(find_model("别克GL8 陆上公务舱"), Some(("GL8", "别克")));
        assert_eq!(find_model("轩逸经典款"), Some(("轩逸", "日产")));
        // 红旗是品牌，不是红色；「白色」才是颜色
        assert_eq!(find_color_in("红旗H5 经典版"), None);
        assert_eq!(find_color_in("凯美瑞 白 2019款"), Some("白"));
        assert_eq!(find_color_in("奥迪A4L 珍珠白色"), Some("白"));
        assert_eq!(find_color_in("奥迪A4L 象牙白"), Some("白"));
        assert_eq!(find_color_in("红色 红旗HS5"), Some("红"), "「红色」单独成词才算");
        assert_eq!(find_color_in("不想买白色的"), None, "「白色的」是半句话，不算");
        assert_eq!(find_color_in("奥迪A4L 2019款"), None);
    }

    #[test]
    fn year_mileage_and_price_are_read_from_a_description() {
        assert_eq!(year_in("2019款 丰田 卡罗拉"), Some(2019));
        assert_eq!(year_in("卡罗拉 19年上牌"), Some(2019));
        assert_eq!(year_in("卡罗拉 2019 1.2T"), Some(2019), "四位的年款可以不带「款」");
        assert_eq!(year_in("3万公里 9.5万 1.5T"), None);
        assert_eq!(year_in("车龄别超过19年"), None, "半句话里的不算");
        assert_eq!(mileage_in("6万公里 9.5万"), Some(60_000));
        assert_eq!(mileage_in("6.5万公里"), Some(65_000));
        assert_eq!(mileage_in("公里数3万"), Some(30_000));
        assert_eq!(mileage_in("9.5万"), None);
        assert_eq!(mileage_in("60000公里 12.8万"), Some(60_000), "不带「万」的公里数");
        assert_eq!(mileage_in("60000 12.8万"), None, "光有数字、后面没跟「公里」的不算");
        assert_eq!(price_in("6万公里 9.5万"), Some(9.5));
        assert_eq!(price_in("12万8"), Some(12.8));
        assert_eq!(price_in("首付1万 售价9.5万"), Some(9.5));
        assert_eq!(price_in("6万公里"), None);
        assert_eq!(price_in("凯美瑞 12.8万 6万公里"), Some(12.8), "后面的 6 万公里不是零头");
        assert_eq!(price_in("128000元 6万公里"), Some(12.8), "写成元的");
        assert_eq!(price_in("准新车 1万公里 送2万装潢"), Some(2.0), "只是提醒：这种介绍会把装潢当成价格，存下来后可以改");

        let mut v = VehicleInput { title: "2019款 丰田 卡罗拉 1.2T 白 6万公里 9.5万".into(), ..VehicleInput::default() };
        v.tidy();
        assert_eq!((v.year, v.mileage, v.price), (Some(2019), Some(60_000), Some(9.5)));
        assert_eq!(v.body_type, "", "标题里没说车身类型就留空");

        // 填过的不会被介绍里的数字盖掉
        let mut given = VehicleInput { title: "2019款 凯美瑞 9.5万".into(), price: Some(8.8), ..VehicleInput::default() };
        given.tidy();
        assert_eq!(given.price, Some(8.8));
    }

    #[test]
    fn tidy_fills_in_what_is_missing_and_normalizes_the_rest() {
        let mut v = VehicleInput {
            title: "  2019款 凯美瑞 白色 ".into(),
            year: Some(19),
            mileage: Some(60000),
            price: Some(128000.0),
            body_type: "三厢".into(),
            transmission: "手自一体".into(),
            ..VehicleInput::default()
        };
        // 年款、价格先用各自的认法过一遍（表格导入就是这么做的）
        v.year = parse_year(&v.year.map(|y| y.to_string()).unwrap_or_default());
        v.price = parse_price("128000", false);
        v.tidy();
        assert_eq!(v.title, "2019款 凯美瑞 白色");
        assert_eq!(v.brand, "丰田", "品牌从标题里认出来");
        assert_eq!(v.model, "凯美瑞");
        assert_eq!(v.year, Some(2019));
        assert_eq!(v.price, Some(12.8));
        assert_eq!(v.body_type, "轿车");
        assert_eq!(v.transmission, "自动");
        assert_eq!(v.color, "白", "颜色从标题里认出来");
        assert_eq!(v.status, "active");

        // 什么都没有的车：补出一个标题来，状态归到在售
        let mut blank = VehicleInput { status: "whatever".into(), ..VehicleInput::default() };
        blank.tidy();
        assert_eq!(blank.title, UNNAMED);
        assert_eq!(blank.status, "active");
        assert!(!blank.is_blank(), "补出标题以后就不算空的了");

        // 描述里带的信息也能认出来
        let mut d = VehicleInput {
            description: "19年 奥迪A4L 时尚型 1.4T 珍珠白色 6万公里 保值".into(),
            ..VehicleInput::default()
        };
        d.tidy();
        assert_eq!(d.brand, "奥迪");
        assert_eq!(d.model, "A4L");
        assert_eq!(d.color, "白");
        assert_eq!(d.displacement, Some(1.4), "描述里的「1.4T」也认出来");
        assert_eq!(d.year, Some(2019), "「19年」也认出来");
        assert_eq!(d.mileage, Some(60000));
        assert_eq!(d.price, None, "描述里没有价格");
        assert_eq!(d.title, "2019款 奥迪 A4L 1.4 白", "标题用认出来的东西拼");

        // 车型那格里连品牌一起写的
        let mut m = VehicleInput { brand: "奥迪".into(), model: "奥迪A4L".into(), ..VehicleInput::default() };
        m.tidy();
        assert_eq!((m.brand.as_str(), m.model.as_str()), ("奥迪", "A4L"));
        let mut m = VehicleInput { brand: "宝马".into(), model: "BMW 3系".into(), ..VehicleInput::default() };
        m.tidy();
        assert_eq!((m.brand.as_str(), m.model.as_str()), ("宝马", "3系"));
        let mut m = VehicleInput { model: "凯美瑞 2.0G 豪华版".into(), ..VehicleInput::default() };
        m.tidy();
        assert_eq!((m.brand.as_str(), m.model.as_str()), ("丰田", "凯美瑞 2.0G 豪华版"), "后面带着别的就原样留");
    }

    #[test]
    fn fingerprint_sees_the_same_car_twice() {
        let a = VehicleInput { brand: "丰田".into(), model: "凯美瑞".into(), year: Some(2019), mileage: Some(60000), price: Some(12.8), color: "白".into(), ..Default::default() };
        let b = VehicleInput { brand: "丰田 ".into(), model: "凯美瑞".into(), year: Some(2019), mileage: Some(60000), price: Some(12.8), color: "白".into(), ..Default::default() };
        assert_eq!(a.fingerprint(), b.fingerprint());
        let c = VehicleInput { price: Some(13.8), ..a.clone() };
        assert_ne!(a.fingerprint(), c.fingerprint(), "价格不一样就是另一台车");
    }
}
