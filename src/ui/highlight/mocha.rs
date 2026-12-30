use syntect::highlighting::{
    Color, FontStyle, ScopeSelectors, StyleModifier, Theme, ThemeItem, ThemeSettings,
};

const TEXT: u32 = 0xcdd6f4;
const OVERLAY: u32 = 0x9399b2;
const GREEN: u32 = 0xa6e3a1;
const PEACH: u32 = 0xfab387;
const PINK: u32 = 0xf5c2e7;
const MAUVE: u32 = 0xcba6f7;
const SKY: u32 = 0x89dceb;
const BLUE: u32 = 0x89b4fa;
const YELLOW: u32 = 0xf9e2af;
const MAROON: u32 = 0xeba0ac;
const RED: u32 = 0xf38ba8;
const TEAL: u32 = 0x94e2d5;

const RULES: &[(&str, u32, FontStyle)] = &[
    ("comment", OVERLAY, FontStyle::ITALIC),
    ("string", GREEN, FontStyle::empty()),
    (
        "constant.numeric, constant.language",
        PEACH,
        FontStyle::empty(),
    ),
    ("constant.character.escape", PINK, FontStyle::empty()),
    ("keyword, storage", MAUVE, FontStyle::empty()),
    ("keyword.operator", SKY, FontStyle::empty()),
    (
        "entity.name.function, support.function",
        BLUE,
        FontStyle::empty(),
    ),
    (
        "entity.name.type, entity.name.struct, entity.name.enum, entity.name.trait, support.type",
        YELLOW,
        FontStyle::empty(),
    ),
    ("variable.parameter", MAROON, FontStyle::empty()),
    ("variable.language", RED, FontStyle::empty()),
    ("support.macro, entity.name.macro", TEAL, FontStyle::empty()),
    ("punctuation", OVERLAY, FontStyle::empty()),
    ("punctuation.definition.string", GREEN, FontStyle::empty()),
    ("punctuation.definition.heading", RED, FontStyle::BOLD),
    ("markup.heading, entity.name.section", RED, FontStyle::BOLD),
    ("markup.bold", MAROON, FontStyle::BOLD),
    ("markup.italic", MAROON, FontStyle::ITALIC),
    ("markup.raw", GREEN, FontStyle::empty()),
    (
        "markup.underline.link, string.other.link",
        BLUE,
        FontStyle::UNDERLINE,
    ),
    ("markup.quote", OVERLAY, FontStyle::ITALIC),
    ("markup.list punctuation", TEAL, FontStyle::empty()),
];

pub fn theme() -> Theme {
    Theme {
        name: Some("Catppuccin Mocha".to_owned()),
        author: None,
        settings: ThemeSettings {
            foreground: Some(rgb(TEXT)),
            ..ThemeSettings::default()
        },
        scopes: RULES
            .iter()
            .filter_map(|&(selector, color, font_style)| {
                Some(ThemeItem {
                    scope: selector.parse::<ScopeSelectors>().ok()?,
                    style: StyleModifier {
                        foreground: Some(rgb(color)),
                        background: None,
                        font_style: Some(font_style),
                    },
                })
            })
            .collect(),
    }
}

fn rgb(hex: u32) -> Color {
    Color {
        r: (hex >> 16) as u8,
        g: (hex >> 8) as u8,
        b: hex as u8,
        a: 0xff,
    }
}
