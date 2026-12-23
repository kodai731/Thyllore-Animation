/// One paragraph of the consent text.
pub struct ConsentClause {
    pub heading: &'static str,
    pub body: &'static str,
}

/// What the helm feedback request shows; a change that promises less raises `CONSENT_VERSION`.
pub struct ConsentText {
    pub title: &'static str,
    pub accept: &'static str,
    pub decline: &'static str,
    pub show_record: &'static str,
    pub clauses: &'static [ConsentClause],
}

pub const CONSENT_TEXT_JA: ConsentText = ConsentText {
    title: "helm の改善に協力する",
    accept: "協力する",
    decline: "しない",
    show_record: "送る内容を見る",
    clauses: &[
        ConsentClause {
            heading: "送るもの",
            body:
                "コマンドバーに入力した文の全てと、helm がそれをどう判定し、あなたがどう応じたか \
                   (確認、取り消し、候補の選択、操作の訂正)。\
                   操作を実行できなかった時は、その理由の種類 (対象が選ばれていない、など)。\
                   シーンにあるオブジェクトの名前は送る前に伏せます。\
                   helm の例文にある一般の語 (「カメラ」など) と同じ名前は伏せません。",
        },
        ConsentClause {
            heading: "送らないもの",
            body: "シーン、ファイル、パス、一般の語と同じでないオブジェクト名、操作の中身、\
                   アカウントや PC の情報。",
        },
        ConsentClause {
            heading: "入力する文について",
            body: "文そのものを送ります。個人情報や機密を入力しないでください。\
                   送る前の記録は、設定の画面で確認して消せます。",
        },
        ConsentClause {
            heading: "通信について",
            body: "協力すると、この機能だけがインターネットに接続します。\
                   ほかの機能 (curve copilot など) の通信の設定は変わりません。",
        },
        ConsentClause {
            heading: "使いみち",
            body: "helm の判定の改善と、その正確さの計測だけに使います。第三者には渡しません。",
        },
        ConsentClause {
            heading: "識別について",
            body: "記録には乱数の id が付き、30 日ごとに作り直されます。\
                   その期間の記録は同じ提出者のものと分かります。\
                   あなたが誰かを示す情報は付きません。",
        },
        ConsentClause {
            heading: "保存と撤回",
            body: "送った記録は 90 日で消えます。いつでもやめられ、\
                   やめると送信は止まり、未送信の記録は消えます。\
                   送信済みの記録は、id を作り直した後は特定できないため、個別には消せません。",
        },
    ],
};

pub const CONSENT_TEXT_EN: ConsentText = ConsentText {
    title: "Help improve helm",
    accept: "Take part",
    decline: "No thanks",
    show_record: "Show what is sent",
    clauses: &[
        ConsentClause {
            heading: "What is sent",
            body: "Every sentence you type into the command bar, how helm judged it and how you \
                   answered (confirm, cancel, picking a candidate, correcting the operation). \
                   When an operation could not run, the kind of reason (such as no target \
                   selected). \
                   Names of the objects in the scene are masked before anything is sent, \
                   except a name that is a common word of helm's own examples (such as \
                   \"camera\").",
        },
        ConsentClause {
            heading: "What is not sent",
            body: "Scenes, files, paths, object names that are not such a common word, the \
                   content of an operation, and information about your account or PC.",
        },
        ConsentClause {
            heading: "About the sentences you type",
            body: "The sentence itself is sent. Do not type personal or confidential information. \
                   Records that were not sent yet can be reviewed and deleted in the settings.",
        },
        ConsentClause {
            heading: "About network access",
            body: "When you take part, this feature alone connects to the internet. \
                   The network settings of other features (such as curve copilot) do not change.",
        },
        ConsentClause {
            heading: "How it is used",
            body: "Only to improve helm's judgement and to measure its accuracy. \
                   It is not given to third parties.",
        },
        ConsentClause {
            heading: "About identification",
            body:
                "Records carry a random id that is replaced every 30 days. Records of one period \
                   are known to come from the same submitter. Nothing that tells who you are is \
                   attached.",
        },
        ConsentClause {
            heading: "Retention and withdrawal",
            body: "Sent records are deleted after 90 days. You can stop at any time; sending then \
                   stops and the records not sent yet are deleted. Records already sent cannot be \
                   deleted one by one, because they cannot be told apart once the id is replaced.",
        },
    ],
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feedback::helm::limits::HelmFeedbackLimits;

    #[test]
    fn both_languages_have_the_same_clauses() {
        assert_eq!(CONSENT_TEXT_JA.clauses.len(), CONSENT_TEXT_EN.clauses.len());
    }

    #[test]
    fn the_text_states_the_default_rotation_period() {
        let rotation_days = HelmFeedbackLimits::default()
            .submitter_rotation_days
            .to_string();

        for text in [&CONSENT_TEXT_JA, &CONSENT_TEXT_EN] {
            assert!(text
                .clauses
                .iter()
                .any(|clause| clause.body.contains(&rotation_days)));
        }
    }
}
