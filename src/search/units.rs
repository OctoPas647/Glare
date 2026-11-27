//! Unit conversion: "5 km to mi", "100f in c", "2 cups in ml", "1.5 gb to mb", "60 mph".

use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Clone, Copy)]
struct Unit {
    dim: &'static str,
    factor: f64,
    display: &'static str,
}

fn table() -> &'static HashMap<String, Unit> {
    static T: OnceLock<HashMap<String, Unit>> = OnceLock::new();
    T.get_or_init(|| {
        let mut m = HashMap::new();
        let mut add = |dim: &'static str, factor: f64, display: &'static str, aliases: &[&'static str]| {
            let u = Unit { dim, factor, display };
            m.insert(display.to_string(), u);
            for a in aliases {
                m.insert(a.to_string(), u);
            }
        };
        // length (m)
        add("length", 1e-9, "nm", &["nanometer", "nanometers"]);
        add("length", 1e-6, "µm", &["um", "micrometer", "micron", "microns"]);
        add("length", 1e-3, "mm", &["millimeter", "millimeters", "millimetre", "мм"]);
        add("length", 1e-2, "cm", &["centimeter", "centimeters", "centimetre", "см"]);
        add("length", 1.0, "m", &["meter", "meters", "metre", "metres", "м"]);
        add("length", 1000.0, "km", &["kilometer", "kilometers", "kilometre", "kms", "км"]);
        add("length", 0.0254, "in", &["inch", "inches", "\""]);
        add("length", 0.3048, "ft", &["foot", "feet", "'"]);
        add("length", 0.9144, "yd", &["yard", "yards"]);
        add("length", 1609.344, "mi", &["mile", "miles"]);
        add("length", 1852.0, "nmi", &["nauticalmile", "nauticalmiles"]);
        add("length", 9.4607e15, "ly", &["lightyear", "lightyears"]);
        // mass (kg)
        add("mass", 1e-6, "mg", &["milligram", "milligrams", "мг"]);
        add("mass", 1e-3, "g", &["gram", "grams", "gr", "гр", "г"]);
        add("mass", 1.0, "kg", &["kilogram", "kilograms", "kilo", "kilos", "кг"]);
        add("mass", 1000.0, "t", &["tonne", "tonnes", "ton", "tons", "т"]);
        add("mass", 0.453_592_37, "lb", &["lbs", "pound", "pounds"]);
        add("mass", 0.028_349_523_125, "oz", &["ounce", "ounces"]);
        add("mass", 6.350_293_18, "st", &["stone", "stones"]);
        // volume (l)
        add("volume", 1e-3, "ml", &["milliliter", "milliliters", "millilitre", "мл"]);
        add("volume", 1e-2, "cl", &["centiliter"]);
        add("volume", 0.1, "dl", &["deciliter"]);
        add("volume", 1.0, "l", &["liter", "liters", "litre", "litres", "л"]);
        add("volume", 1000.0, "m3", &["m³", "cubicmeter", "cubicmeters"]);
        add("volume", 1e-3, "cm3", &["cm³", "cc"]);
        add("volume", 3.785_411_784, "gal", &["gallon", "gallons"]);
        add("volume", 0.946_352_946, "qt", &["quart", "quarts"]);
        add("volume", 0.473_176_473, "pt", &["pint", "pints"]);
        add("volume", 0.236_588_236_5, "cup", &["cups"]);
        add("volume", 0.029_573_529_562_5, "floz", &["fluidounce", "fluidounces"]);
        add("volume", 0.014_786_764_781_25, "tbsp", &["tablespoon", "tablespoons"]);
        add("volume", 0.004_928_921_593_75, "tsp", &["teaspoon", "teaspoons"]);
        // area (m2)
        add("area", 1e-6, "mm2", &["mm²"]);
        add("area", 1e-4, "cm2", &["cm²"]);
        add("area", 1.0, "m2", &["m²", "sqm"]);
        add("area", 1e6, "km2", &["km²", "sqkm"]);
        add("area", 1e4, "ha", &["hectare", "hectares"]);
        add("area", 4046.856_422_4, "acre", &["acres"]);
        add("area", 0.092_903_04, "ft2", &["ft²", "sqft"]);
        add("area", 0.000_645_16, "in2", &["in²", "sqin"]);
        add("area", 2_589_988.110_336, "mi2", &["mi²", "sqmi"]);
        // speed (m/s)
        add("speed", 1.0, "m/s", &["mps"]);
        add("speed", 1.0 / 3.6, "km/h", &["kmh", "kph", "kmph", "км/ч"]);
        add("speed", 0.44704, "mph", &[]);
        add("speed", 1852.0 / 3600.0, "kn", &["knot", "knots"]);
        add("speed", 0.3048, "ft/s", &["fps"]);
        // time (s)
        add("time", 1e-3, "ms", &["millisecond", "milliseconds"]);
        add("time", 1.0, "s", &["sec", "secs", "second", "seconds", "сек"]);
        add("time", 60.0, "min", &["mins", "minute", "minutes", "мин"]);
        add("time", 3600.0, "h", &["hr", "hrs", "hour", "hours", "ч"]);
        add("time", 86400.0, "day", &["days", "d", "дни", "ден"]);
        add("time", 604800.0, "week", &["weeks", "wk"]);
        add("time", 2_629_746.0, "month", &["months"]);
        add("time", 31_556_952.0, "year", &["years", "yr", "yrs"]);
        // data (bytes)
        add("data", 0.125, "bit", &["bits"]);
        add("data", 1.0, "B", &["byte", "bytes"]);
        add("data", 1e3, "KB", &["kb", "kilobyte", "kilobytes"]);
        add("data", 1e6, "MB", &["mb", "megabyte", "megabytes"]);
        add("data", 1e9, "GB", &["gb", "gigabyte", "gigabytes"]);
        add("data", 1e12, "TB", &["tb", "terabyte", "terabytes"]);
        add("data", 1024.0, "KiB", &["kib"]);
        add("data", 1_048_576.0, "MiB", &["mib"]);
        add("data", 1_073_741_824.0, "GiB", &["gib"]);
        add("data", 1_099_511_627_776.0, "TiB", &["tib"]);
        add("data", 125_000.0, "Mbit", &["mbit", "mbits", "megabit", "megabits"]);
        add("data", 125_000_000.0, "Gbit", &["gbit", "gbits", "gigabit", "gigabits"]);
        // temperature (special-cased)
        add("temp", 1.0, "°C", &["c", "C", "°c", "celsius", "°", "degc"]);
        add("temp", 1.0, "°F", &["f", "F", "°f", "fahrenheit", "degf"]);
        add("temp", 1.0, "K", &["k", "kelvin"]);
        // energy (J)
        add("energy", 1.0, "J", &["j", "joule", "joules"]);
        add("energy", 1000.0, "kJ", &["kj", "kilojoule", "kilojoules"]);
        add("energy", 4.184, "cal", &["calorie", "calories"]);
        add("energy", 4184.0, "kcal", &["kilocalorie", "kilocalories"]);
        add("energy", 3600.0, "Wh", &["wh"]);
        add("energy", 3.6e6, "kWh", &["kwh"]);
        // power (W)
        add("power", 1.0, "W", &["w", "watt", "watts"]);
        add("power", 1000.0, "kW", &["kw", "kilowatt", "kilowatts"]);
        add("power", 745.699_871_582_27, "hp", &["horsepower"]);
        add("power", 735.498_75, "PS", &["ps", "кс"]);
        // pressure (Pa)
        add("pressure", 1.0, "Pa", &["pa"]);
        add("pressure", 1000.0, "kPa", &["kpa"]);
        add("pressure", 1e5, "bar", &["bars"]);
        add("pressure", 6894.757_293_168, "psi", &[]);
        add("pressure", 101_325.0, "atm", &[]);
        // angle (rad)
        add("angle", std::f64::consts::PI / 180.0, "deg", &["degree", "degrees"]);
        add("angle", 1.0, "rad", &["radian", "radians"]);
        m
    })
}

fn defaults(dim: &str) -> &'static [&'static str] {
    match dim {
        "length" => &["m", "km", "mi", "ft", "in", "cm"],
        "mass" => &["kg", "g", "lb", "oz"],
        "volume" => &["l", "ml", "gal", "cup"],
        "area" => &["m2", "km2", "ha", "acre", "ft2"],
        "speed" => &["km/h", "mph", "m/s", "kn"],
        "time" => &["s", "min", "h", "day", "week"],
        "data" => &["B", "KB", "MB", "GB", "TB"],
        "temp" => &["°C", "°F", "K"],
        "energy" => &["kJ", "kcal", "kWh"],
        "power" => &["W", "kW", "hp"],
        "pressure" => &["bar", "psi", "kPa", "atm"],
        "angle" => &["deg", "rad"],
        _ => &[],
    }
}

fn find(raw: &str) -> Option<Unit> {
    let s: String = raw.trim().chars().filter(|c| !c.is_whitespace()).collect();
    let t = table();
    t.get(&s)
        .or_else(|| t.get(&s.to_lowercase()))
        .or_else(|| s.strip_suffix('s').and_then(|x| t.get(&x.to_lowercase())))
        .copied()
}

fn convert(v: f64, from: Unit, to: Unit) -> f64 {
    if from.dim != "temp" {
        return v * from.factor / to.factor;
    }
    let c = match from.display {
        "°F" => (v - 32.0) * 5.0 / 9.0,
        "K" => v - 273.15,
        _ => v,
    };
    match to.display {
        "°F" => c * 9.0 / 5.0 + 32.0,
        "K" => c + 273.15,
        _ => c,
    }
}

pub struct Conversion {
    pub value: f64,
    pub from: &'static str,
    pub result: f64,
    pub to: &'static str,
}

/// Split "5.5km" / "5 km" into (number, rest).
fn split_number(s: &str) -> Option<(f64, &str)> {
    let s = s.trim_start();
    let end = s
        .char_indices()
        .find(|(_, c)| !(c.is_ascii_digit() || *c == '.' || *c == ',' || *c == '-' || *c == '+'))
        .map(|(i, _)| i)
        .unwrap_or(s.len());
    if end == 0 {
        return None;
    }
    let n: f64 = s[..end].replace(',', ".").parse().ok()?;
    Some((n, s[end..].trim()))
}

pub fn try_convert(query: &str) -> Vec<Conversion> {
    let mut out = Vec::new();
    let Some((n, rest)) = split_number(query) else { return out };
    if rest.is_empty() {
        return out;
    }
    let lower = rest.to_lowercase();
    // "<from> to <to>"
    for sep in [" to ", " in ", " into ", " as ", " = ", " -> ", " → ", " в "] {
        if let Some(i) = lower.find(sep) {
            let (from, to) = (&rest[..i], &rest[i + sep.len()..]);
            if let (Some(f), Some(t)) = (find(from), find(to)) {
                if f.dim == t.dim {
                    out.push(Conversion { value: n, from: f.display, result: convert(n, f, t), to: t.display });
                }
            }
            return out;
        }
    }
    // "<n> <unit>" alone -> a few useful conversions
    if let Some(f) = find(rest) {
        let t = table();
        for d in defaults(f.dim) {
            let to = t[*d];
            if to.display == f.display {
                continue;
            }
            out.push(Conversion { value: n, from: f.display, result: convert(n, f, to), to: to.display });
            if out.len() == 3 {
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn conversions() {
        let c = try_convert("5 km to mi");
        assert!((c[0].result - 3.106855961).abs() < 1e-6);
        let c = try_convert("100f in c");
        assert!((c[0].result - 37.7777).abs() < 1e-3);
        let c = try_convert("1.5 gb to mb");
        assert_eq!(c[0].result, 1500.0);
        assert_eq!(try_convert("60 mph").len(), 3);
        assert!(try_convert("chrome").is_empty());
        assert!(try_convert("5 apples").is_empty());
    }
}
