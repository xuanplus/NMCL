//! 统一 24×24 线性图标族：1.8px 描边、圆角端点，颜色由 text_color 注入。

use gpui::prelude::*;
use gpui::{px, rgb, svg, Svg};

macro_rules! icon_svg {
    ($body:literal) => {
        concat!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"1.8\" stroke-linecap=\"round\" stroke-linejoin=\"round\">",
            $body,
            "</svg>"
        )
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Gamepad,
    User,
    Terminal,
    Sliders,
    Plus,
    Folder,
    Download,
    Upload,
    Play,
    Pencil,
    Trash,
    Copy,
    Refresh,
    Search,
    Close,
    ChevronLeft,
    ChevronRight,
    ChevronDown,
    Check,
    Sun,
    Moon,
    Contrast,
    Box,
    Image,
    Sparkles,
    Puzzle,
    Tag,
    Info,
    Alert,
    External,
    More,
    Power,
    Cpu,
    Coffee,
    Layers,
    Minus,
    Square,
    X,
    Globe,
    Package,
    Wrench,
    GrassBlock,
    Chest,
    Diamond,
    Fabric,
    Forge,
    NeoForge,
}

impl Icon {
    pub fn svg_data(self) -> &'static str {
        match self {
            Self::Gamepad => icon_svg!(
                "<line x1=\"6\" y1=\"12\" x2=\"10\" y2=\"12\"/><line x1=\"8\" y1=\"10\" x2=\"8\" y2=\"14\"/><line x1=\"15\" y1=\"13\" x2=\"15.01\" y2=\"13\"/><line x1=\"18\" y1=\"11\" x2=\"18.01\" y2=\"11\"/><rect width=\"20\" height=\"12\" x=\"2\" y=\"6\" rx=\"3\"/>"
            ),
            Self::User => icon_svg!(
                "<path d=\"M19 21v-2a4 4 0 0 0-4-4H9a4 4 0 0 0-4 4v2\"/><circle cx=\"12\" cy=\"7\" r=\"4\"/>"
            ),
            Self::Terminal => icon_svg!(
                "<polyline points=\"4 17 10 11 4 5\"/><line x1=\"12\" y1=\"19\" x2=\"20\" y2=\"19\"/>"
            ),
            Self::Sliders => icon_svg!(
                "<line x1=\"4\" y1=\"21\" x2=\"4\" y2=\"14\"/><line x1=\"4\" y1=\"10\" x2=\"4\" y2=\"3\"/><line x1=\"12\" y1=\"21\" x2=\"12\" y2=\"12\"/><line x1=\"12\" y1=\"8\" x2=\"12\" y2=\"3\"/><line x1=\"20\" y1=\"21\" x2=\"20\" y2=\"16\"/><line x1=\"20\" y1=\"12\" x2=\"20\" y2=\"3\"/><line x1=\"2\" y1=\"14\" x2=\"6\" y2=\"14\"/><line x1=\"10\" y1=\"8\" x2=\"14\" y2=\"8\"/><line x1=\"18\" y1=\"16\" x2=\"22\" y2=\"16\"/>"
            ),
            Self::Plus => icon_svg!("<line x1=\"12\" y1=\"5\" x2=\"12\" y2=\"19\"/><line x1=\"5\" y1=\"12\" x2=\"19\" y2=\"12\"/>"),
            Self::Folder => icon_svg!(
                "<path d=\"M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2Z\"/>"
            ),
            Self::Download => icon_svg!(
                "<path d=\"M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4\"/><polyline points=\"7 10 12 15 17 10\"/><line x1=\"12\" y1=\"15\" x2=\"12\" y2=\"3\"/>"
            ),
            Self::Upload => icon_svg!(
                "<path d=\"M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4\"/><polyline points=\"17 8 12 3 7 8\"/><line x1=\"12\" y1=\"3\" x2=\"12\" y2=\"15\"/>"
            ),
            Self::Play => icon_svg!("<polygon points=\"7 4 20 12 7 20 7 4\"/>"),
            Self::Pencil => icon_svg!(
                "<path d=\"M21.2 6.8a2.8 2.8 0 0 0-4-4L4 16v4h4Z\"/><line x1=\"14\" y1=\"6\" x2=\"18\" y2=\"10\"/>"
            ),
            Self::Trash => icon_svg!(
                "<path d=\"M3 6h18\"/><path d=\"M8 6V4a1 1 0 0 1 1-1h6a1 1 0 0 1 1 1v2\"/><path d=\"M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6\"/><line x1=\"10\" y1=\"11\" x2=\"10\" y2=\"17\"/><line x1=\"14\" y1=\"11\" x2=\"14\" y2=\"17\"/>"
            ),
            Self::Copy => icon_svg!(
                "<rect width=\"13\" height=\"13\" x=\"9\" y=\"9\" rx=\"2\"/><path d=\"M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1\"/>"
            ),
            Self::Refresh => icon_svg!(
                "<path d=\"M21 12a9 9 0 1 1-3-6.7L21 8\"/><polyline points=\"21 3 21 8 16 8\"/>"
            ),
            Self::Search => icon_svg!("<circle cx=\"11\" cy=\"11\" r=\"7\"/><line x1=\"20\" y1=\"20\" x2=\"16\" y2=\"16\"/>"),
            Self::Close | Self::X => icon_svg!("<line x1=\"6\" y1=\"6\" x2=\"18\" y2=\"18\"/><line x1=\"18\" y1=\"6\" x2=\"6\" y2=\"18\"/>"),
            Self::ChevronLeft => icon_svg!("<polyline points=\"15 18 9 12 15 6\"/>"),
            Self::ChevronRight => icon_svg!("<polyline points=\"9 18 15 12 9 6\"/>"),
            Self::ChevronDown => icon_svg!("<polyline points=\"6 9 12 15 18 9\"/>"),
            Self::Check => icon_svg!("<polyline points=\"4 12 9 17 20 6\"/>"),
            Self::Sun => icon_svg!(
                "<circle cx=\"12\" cy=\"12\" r=\"4\"/><line x1=\"12\" y1=\"2\" x2=\"12\" y2=\"4\"/><line x1=\"12\" y1=\"20\" x2=\"12\" y2=\"22\"/><line x1=\"2\" y1=\"12\" x2=\"4\" y2=\"12\"/><line x1=\"20\" y1=\"12\" x2=\"22\" y2=\"12\"/><line x1=\"4.9\" y1=\"4.9\" x2=\"6.3\" y2=\"6.3\"/><line x1=\"17.7\" y1=\"17.7\" x2=\"19.1\" y2=\"19.1\"/><line x1=\"17.7\" y1=\"6.3\" x2=\"19.1\" y2=\"4.9\"/><line x1=\"4.9\" y1=\"19.1\" x2=\"6.3\" y2=\"17.7\"/>"
            ),
            Self::Moon => icon_svg!("<path d=\"M21 12.8A9 9 0 1 1 11.2 3 7 7 0 0 0 21 12.8Z\"/>"),
            Self::Contrast => icon_svg!(
                "<circle cx=\"12\" cy=\"12\" r=\"9\"/><path d=\"M12 3v18\" /><path d=\"M12 3a9 9 0 0 1 0 18Z\" fill=\"currentColor\" stroke=\"none\"/>"
            ),
            Self::Box | Self::Package => icon_svg!(
                "<path d=\"M21 8v8a2 2 0 0 1-1 1.7l-7 4a2 2 0 0 1-2 0l-7-4A2 2 0 0 1 3 16V8a2 2 0 0 1 1-1.7l7-4a2 2 0 0 1 2 0l7 4A2 2 0 0 1 21 8Z\"/><polyline points=\"3.3 7 12 12 20.7 7\"/><line x1=\"12\" y1=\"22\" x2=\"12\" y2=\"12\"/>"
            ),
            Self::Image => icon_svg!(
                "<rect width=\"18\" height=\"18\" x=\"3\" y=\"3\" rx=\"2\"/><circle cx=\"9\" cy=\"9\" r=\"2\"/><path d=\"m21 15-4.5-4.5L5 21\"/>"
            ),
            Self::GrassBlock => icon_svg!(
                "<path d=\"M12 2.8 21 7.8v8.4L12 21.2 3 16.2V7.8Z\"/><path d=\"M3 7.8 12 12.8l9-5\"/><path d=\"M12 12.8v8.4\"/><path d=\"M5 9.2 9.6 6.6\"/><path d=\"M15 14.3l3.5-2\"/><path d=\"M7.3 13.2l2.2-1.2\"/>"
            ),
            Self::Chest => icon_svg!(
                "<path d=\"M4 8.5a2 2 0 0 1 2-2h12a2 2 0 0 1 2 2V19a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2Z\"/><path d=\"M4 11h16\"/><rect x=\"10\" y=\"10\" width=\"4\" height=\"4\" rx=\"1\"/><path d=\"M8 6.5V5a2 2 0 0 1 2-2h4a2 2 0 0 1 2 2v1.5\"/>"
            ),
            Self::Diamond => icon_svg!(
                "<path d=\"M6 3h12l3 6-9 12L3 9Z\"/><path d=\"M3 9h18\"/><path d=\"m6 3 3 6 3 12 3-12 3-6\"/>"
            ),
            Self::Fabric => icon_svg!(
                "<path d=\"M8 4h8v4H8Z\"/><path d=\"M6 8h12v12H6Z\"/><path d=\"M9 12h6\"/><path d=\"M9 15h6\"/><path d=\"M9 18h6\"/><path d=\"M8 4 6 8\"/><path d=\"M16 4l2 4\"/>"
            ),
            Self::Forge => icon_svg!(
                "<path d=\"M3 9h10v3H9v3H7v3H3Z\"/><path d=\"M13 9h5a3 3 0 0 1 3 3v3h-8\"/><path d=\"M9 12h4\"/>"
            ),
            Self::NeoForge => icon_svg!(
                "<path d=\"M3 10h9v3H8v3H6v3H3Z\"/><path d=\"M12 10h4a3 3 0 0 1 3 3v3h-7\"/><path d=\"M17 3v3\"/><path d=\"M15.5 4.5h3\"/>"
            ),
            Self::Sparkles => icon_svg!(
                "<path d=\"m12 3 1.9 5.1L19 10l-5.1 1.9L12 17l-1.9-5.1L5 10l5.1-1.9Z\"/><path d=\"M19 16v3\"/><path d=\"M17.5 17.5h3\"/>"
            ),
            Self::Puzzle => icon_svg!(
                "<path d=\"M19 13h2a2 2 0 0 1 0 4h-2v3a1 1 0 0 1-1 1h-3v-2a2 2 0 1 0-4 0v2H8a1 1 0 0 1-1-1v-3H5a2 2 0 0 1 0-4h2V8a1 1 0 0 1 1-1h3V5a2 2 0 1 1 4 0v2h3a1 1 0 0 1 1 1Z\"/>"
            ),
            Self::Tag => icon_svg!(
                "<path d=\"M20.6 13.4 12 22l-9-9V4h9l8.6 8.6a1.4 1.4 0 0 1 0 1.8Z\"/><circle cx=\"7.5\" cy=\"7.5\" r=\"1.2\" fill=\"currentColor\" stroke=\"none\"/>"
            ),
            Self::Info => icon_svg!("<circle cx=\"12\" cy=\"12\" r=\"9\"/><line x1=\"12\" y1=\"11\" x2=\"12\" y2=\"16\"/><line x1=\"12\" y1=\"8\" x2=\"12.01\" y2=\"8\"/>"),
            Self::Alert => icon_svg!(
                "<path d=\"M10.3 3.9 1.9 18a2 2 0 0 0 1.7 3h16.8a2 2 0 0 0 1.7-3L13.7 3.9a2 2 0 0 0-3.4 0Z\"/><line x1=\"12\" y1=\"9\" x2=\"12\" y2=\"13\"/><line x1=\"12\" y1=\"17\" x2=\"12.01\" y2=\"17\"/>"
            ),
            Self::External => icon_svg!(
                "<path d=\"M15 3h6v6\"/><polyline points=\"10 14 21 3\"/><path d=\"M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6\"/>"
            ),
            Self::More => icon_svg!("<circle cx=\"5\" cy=\"12\" r=\"1\"/><circle cx=\"12\" cy=\"12\" r=\"1\"/><circle cx=\"19\" cy=\"12\" r=\"1\"/>"),
            Self::Power => icon_svg!("<path d=\"M12 2v10\"/><path d=\"M18.4 5.6a9 9 0 1 1-12.8 0\"/>"),
            Self::Cpu => icon_svg!(
                "<rect width=\"12\" height=\"12\" x=\"6\" y=\"6\" rx=\"2\"/><path d=\"M9 2v4M15 2v4M9 18v4M15 18v4M2 9h4M2 15h4M18 9h4M18 15h4\"/>"
            ),
            Self::Coffee => icon_svg!(
                "<path d=\"M17 8h1a4 4 0 1 1 0 8h-1\"/><path d=\"M3 8h14v9a4 4 0 0 1-4 4H7a4 4 0 0 1-4-4Z\"/><line x1=\"6\" y1=\"2\" x2=\"6\" y2=\"4\"/><line x1=\"10\" y1=\"2\" x2=\"10\" y2=\"4\"/><line x1=\"14\" y1=\"2\" x2=\"14\" y2=\"4\"/>"
            ),
            Self::Layers => icon_svg!(
                "<path d=\"m12 2 9 5-9 5-9-5Z\"/><path d=\"m3 12 9 5 9-5\"/><path d=\"m3 17 9 5 9-5\"/>"
            ),
            Self::Minus => icon_svg!("<line x1=\"5\" y1=\"12\" x2=\"19\" y2=\"12\"/>"),
            Self::Square => icon_svg!("<rect width=\"14\" height=\"14\" x=\"5\" y=\"5\" rx=\"1\"/>"),
            Self::Globe => icon_svg!(
                "<circle cx=\"12\" cy=\"12\" r=\"9\"/><path d=\"M3 12h18\"/><path d=\"M12 3a14 14 0 0 1 0 18 14 14 0 0 1 0-18Z\"/>"
            ),
            Self::Wrench => icon_svg!(
                "<path d=\"M14.7 6.3a4.5 4.5 0 0 0-6 5.7L3 17.7V21h3.3l5.7-5.7a4.5 4.5 0 0 0 5.7-6L14 13l-3-3Z\"/>"
            ),
        }
    }

    pub fn render(self, size: f32, color: u32) -> Svg {
        svg()
            .data(self.svg_data().as_bytes())
            .w(px(size))
            .h(px(size))
            .text_color(rgb(color))
            .flex_shrink_0()
    }
}
