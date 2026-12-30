//! 随程序打包的字体:Linear 风用 Inter,可爱风用 Nunito。
//!
//! - Inter 4.1(rsms/inter 发布页的 `extras/ttf`):静态的 400、600 两个字重。
//! - Nunito(googlefonts/nunito 的 `fonts/variable`):上游已不再发布静态字体,
//!   旧版静态字体里又没有设计要的 500,所以用官方的可变字体,覆盖 200 ~ 1000。
//!
//! 两者都是 SIL OFL 1.1,许可文件在 `fonts/` 里。启动时从内存注册。

pub struct Font {
    /// 文件名
    pub file: &'static str,
    /// 字体族名
    pub family: &'static str,
    pub data: &'static [u8],
}

pub const ALL: &[Font] = &[
    Font {
        file: "Inter-Regular.ttf",
        family: "Inter",
        data: include_bytes!("../fonts/Inter-Regular.ttf"),
    },
    Font {
        file: "Inter-SemiBold.ttf",
        family: "Inter",
        data: include_bytes!("../fonts/Inter-SemiBold.ttf"),
    },
    Font {
        file: "Nunito-Variable.ttf",
        family: "Nunito",
        data: include_bytes!("../fonts/Nunito-Variable.ttf"),
    },
];

/// 打包的字体族名(去重,按出现顺序)。
pub fn families() -> Vec<&'static str> {
    let mut out: Vec<&str> = Vec::new();
    for f in ALL {
        if !out.contains(&f.family) {
            out.push(f.family);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_fonts_are_truetype() {
        for f in ALL {
            assert_eq!(&f.data[..4], &[0, 1, 0, 0], "{} 不是 TrueType", f.file);
        }
        assert_eq!(families(), ["Inter", "Nunito"]);
    }
}
