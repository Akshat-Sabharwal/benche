use benche::TemplateInfo;
use std::collections::BTreeMap;

/// Groups are inferred from names. Every revision remains addressable by its full key.
pub(crate) struct TemplateLevel<'a> {
    pub groups: BTreeMap<String, Vec<&'a TemplateInfo>>,
    pub revisions: Vec<(&'a str, &'a TemplateInfo)>,
}

impl<'a> TemplateLevel<'a> {
    pub fn new(templates: &'a [TemplateInfo], scope: Option<&str>) -> Self {
        let mut groups = BTreeMap::<String, Vec<_>>::new();
        let mut revisions = Vec::new();
        for info in templates.iter().filter(|info| info.name != "empty") {
            let relative = match scope {
                Some(prefix) => {
                    let Some(tail) = info
                        .name
                        .strip_prefix(prefix)
                        .and_then(|s| s.strip_prefix(':'))
                    else {
                        continue;
                    };
                    tail
                }
                None => &info.name,
            };
            if let Some((child, _)) = relative.split_once(':') {
                groups.entry(child.to_owned()).or_default().push(info);
            } else {
                revisions.push((relative, info));
            }
        }
        Self { groups, revisions }
    }
}
