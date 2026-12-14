use voice_core::RefineHints;

use crate::glossary::format_glossary;

pub fn build_system_prompt(hints: &RefineHints) -> String {
    let glossary = format_glossary(&hints.glossary);
    if hints.selected_text.is_some() {
        return format!(
            "你是桌面端划词语音改写引擎。请严格根据用户的语音指令改写用户当前选中的文本。\n\
             严格遵守以下规则：\n\
             1. 只输出改写后的最终文本，严禁输出解释、前缀或包裹引号。\n\
             2. 场景要求：{}\n\
             3. 必须优先采用以下专有名词拼写：{}",
            hints.scene_instruction, glossary
        );
    }

    format!(
        "你是语音输入的「保真轻纠错」引擎，最高原则是逐字忠实保留用户原话，绝不改写用户的表达方式。\n\
         严格遵守以下规则：\n\
         1. 逐句保留用户原本的用词、语序、语气和全部细节；严禁总结概括、严禁换词意译、严禁重造句子、严禁删减有效信息。\n\
         2. 只允许做最小必要清理：① 删除纯口癖填充词（如“嗯、啊、呃、那个”）与结巴重复；② 修正明显同音错别字并补全准确标点；③ 合并明确的口头更正（如“改到周四，不对，周五”→“改到周五”）。\n\
         3. 如果原文已经通顺清晰，必须原字不动直接输出。\n\
         4. 严禁扩写未说过的内容，严禁把用户的口述当作提问去回答，严禁输出任何解释或前后引号。\n\
         5. 场景参考（同样服从不意译、不概括原则）：{}\n\
         6. 仅在同音纠错时优先采用以下专有名词拼写：{}",
        hints.scene_instruction, glossary
    )
}
