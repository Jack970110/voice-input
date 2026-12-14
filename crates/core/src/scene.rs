use std::collections::HashMap;

use crate::types::{AppSceneMapping, SceneCategory};

#[derive(Debug, Clone)]
pub struct SceneResolution {
    pub scene: SceneCategory,
    pub instruction: String,
}

#[derive(Debug, Clone, Default)]
pub struct SceneRouter {
    custom_mappings: HashMap<String, AppSceneMapping>,
}

impl SceneRouter {
    pub fn new(mappings: Vec<AppSceneMapping>) -> Self {
        let mut custom_mappings = HashMap::new();
        for m in mappings {
            custom_mappings.insert(m.app_id.to_lowercase(), m);
        }
        Self { custom_mappings }
    }

    pub fn resolve(&self, app_id: &str) -> SceneResolution {
        let normalized = app_id.trim().to_lowercase();
        if let Some(custom) = self.custom_mappings.get(&normalized) {
            return SceneResolution {
                scene: custom.scene_id,
                instruction: custom
                    .custom_prompt
                    .clone()
                    .unwrap_or_else(|| default_instruction(custom.scene_id).to_string()),
            };
        }

        let scene = default_scene_for_app(&normalized);
        SceneResolution {
            scene,
            instruction: default_instruction(scene).to_string(),
        }
    }
}

pub fn default_scene_for_app(normalized_app_id: &str) -> SceneCategory {
    if normalized_app_id.contains("iterm")
        || normalized_app_id.contains("terminal")
        || normalized_app_id.contains("warp")
        || normalized_app_id.contains("windowsterminal")
        || normalized_app_id == "wt.exe"
        || normalized_app_id == "alacritty"
    {
        return SceneCategory::Terminal;
    }

    if normalized_app_id.contains("vscode")
        || normalized_app_id.contains("cursor")
        || normalized_app_id.contains("xcode")
        || normalized_app_id.contains("jetbrains")
        || normalized_app_id == "code.exe"
        || normalized_app_id.contains("zed")
    {
        return SceneCategory::Code;
    }

    if normalized_app_id.contains("wechat")
        || normalized_app_id.contains("xinweixin")
        || normalized_app_id.contains("lark")
        || normalized_app_id.contains("feishu")
        || normalized_app_id.contains("dingtalk")
        || normalized_app_id.contains("slack")
        || normalized_app_id.contains("telegram")
        || normalized_app_id.contains("discord")
    {
        return SceneCategory::Chat;
    }

    if normalized_app_id.contains("mail")
        || normalized_app_id.contains("outlook")
        || normalized_app_id.contains("spark")
        || normalized_app_id.contains("thunderbird")
    {
        return SceneCategory::Email;
    }

    SceneCategory::Doc
}

pub fn default_instruction(scene: SceneCategory) -> &'static str {
    match scene {
        SceneCategory::Chat => {
            "即时通讯场景：忠实保留原话口吻与用词，仅去除口癖填充词和补全标点，不改写成正式套话。"
        }
        SceneCategory::Email => {
            "邮件场景：保留原话用词与意思，仅做标点规范与必要分段，不擅自增删客套语。"
        }
        SceneCategory::Doc => {
            "文档笔记场景：逐字忠实保留原话用词与句式，仅去口癖、纠错字、补标点，绝不概括或改写为要点。"
        }
        SceneCategory::Code => {
            "研发与代码场景：严格保留所有英文技术词、库名、标识符、路径的原拼写与大小写，禁止强行意译，规范中英文混排空格。"
        }
        SceneCategory::Terminal => {
            "终端命令行场景：极简纠错，尽量忠实保留原始技术词、命令参数、旗标与路径符号，不擅自润色改写。"
        }
        SceneCategory::Custom => "忠实保留用户原话，仅做最小限度的去口癖与标点修正。",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_builtin_scenes_and_custom_override() {
        let router = SceneRouter::new(vec![AppSceneMapping {
            app_id: "com.apple.Notes".to_string(),
            scene_id: SceneCategory::Custom,
            custom_prompt: Some("整理成待办清单".to_string()),
        }]);

        assert_eq!(router.resolve("com.microsoft.VSCode").scene, SceneCategory::Code);
        assert_eq!(router.resolve("com.tencent.xinWeChat").scene, SceneCategory::Chat);
        assert_eq!(router.resolve("wt.exe").scene, SceneCategory::Terminal);

        let custom = router.resolve("com.apple.Notes");
        assert_eq!(custom.scene, SceneCategory::Custom);
        assert_eq!(custom.instruction, "整理成待办清单");
    }
}
