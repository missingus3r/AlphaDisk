//! Categories as the interface shows them (src/categories.ts); ids match `Category` in the engine.

pub struct Cat {
    /// Legend label (plural).
    pub label: &'static str,
    /// Row tag (singular, short).
    pub tag: &'static str,
    /// 0xRRGGBB
    pub color: u32,
    /// Value for `tipo:` in the search syntax.
    pub query: &'static str,
}

/// The cells of used space not indexed yet, and of free space.
pub const ANALYZING_COLOR: u32 = 0x3F3F46;
pub const FREE_COLOR: u32 = 0x1E1E22;

pub const CATEGORIES: [Cat; 10] = [
    Cat { label: "Video y audio", tag: "Video", color: 0xA855F7, query: "video" },
    Cat { label: "Imágenes", tag: "Imagen", color: 0xEC4899, query: "imagenes" },
    Cat { label: "Documentos", tag: "Documento", color: 0xEAB308, query: "documentos" },
    Cat { label: "Desarrollo", tag: "Desarrollo", color: 0x22C55E, query: "desarrollo" },
    Cat { label: "Modelos IA", tag: "Modelo IA", color: 0xF97316, query: "modelos" },
    Cat { label: "Apps", tag: "App", color: 0x38BDF8, query: "apps" },
    Cat { label: "Datos de apps", tag: "Datos de app", color: 0x6366F1, query: "datos" },
    Cat { label: "Comprimidos", tag: "Comprimido", color: 0x14B8A6, query: "comprimidos" },
    Cat { label: "Sistema", tag: "Sistema", color: 0x64748B, query: "sistema" },
    Cat { label: "Otros", tag: "Otro", color: 0x8B8B93, query: "otros" },
];

/// An unknown id is «Otros».
pub fn category(id: u8) -> &'static Cat {
    CATEGORIES.get(id as usize).unwrap_or(&CATEGORIES[9])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_ids_are_otros() {
        assert_eq!(category(0).query, "video");
        assert_eq!(category(9).label, "Otros");
        assert_eq!(category(200).label, "Otros");
    }
}
