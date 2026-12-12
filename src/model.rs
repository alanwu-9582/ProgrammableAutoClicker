//! Scripts, groups and blocks, read and written in the Python version's
//! `.atc` format (schema v5) so files move freely between the two.

use crate::{i18n::tr, schedule, targets};
use serde_json::{Map, Value, json};

pub const SCHEMA_VERSION: i64 = 5;
const LEGACY_LOOP_GROUP: &str = "Repeater";

#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub key: String,
    pub params: Vec<Value>,
    pub enabled: bool,
    pub note: String,
    pub children: Vec<Action>,
    pub else_children: Vec<Action>,
    pub elifs: Vec<Action>,
    pub has_else: bool,
}

impl Action {
    pub fn new(key: &str, params: Vec<Value>) -> Self {
        Action {
            key: key.to_string(),
            params,
            enabled: true,
            note: String::new(),
            children: vec![],
            else_children: vec![],
            elifs: vec![],
            has_else: false,
        }
    }

    pub fn to_json(&self) -> Value {
        let mut data = Map::new();
        data.insert("action".into(), json!(self.key));
        data.insert("params".into(), Value::Array(self.params.clone()));
        if !self.enabled {
            data.insert("enabled".into(), json!(false));
        }
        if !self.note.is_empty() {
            data.insert("note".into(), json!(self.note));
        }
        if !self.children.is_empty() {
            data.insert("children".into(), list_json(&self.children));
        }
        if !self.elifs.is_empty() {
            data.insert("elif".into(), list_json(&self.elifs));
        }
        if self.has_else || !self.else_children.is_empty() {
            // explicit when false too: Else switched off but still holding blocks
            data.insert("has_else".into(), json!(self.has_else));
        }
        if !self.else_children.is_empty() {
            data.insert("else".into(), list_json(&self.else_children));
        }
        Value::Object(data)
    }

    pub fn from_json(data: &Value) -> Action {
        let mut key = data.get("action").and_then(Value::as_str).unwrap_or("").to_string();
        let mut params = data.get("params").and_then(Value::as_array).cloned().unwrap_or_default();
        if key == "add_var" {
            // v4 "Change variable" is now a Calculate block
            let name = params.first().map(value_text).unwrap_or_else(|| "count".into());
            let amount = params.get(1).and_then(as_f64).unwrap_or(1.0);
            let shown = if amount.fract() == 0.0 {
                format!("{}", amount.abs() as i64)
            } else {
                format!("{}", amount.abs())
            };
            key = "calc".into();
            params = vec![json!(name), json!(name), json!(if amount < 0.0 { "-" } else { "+" }), json!(shown)];
        }
        let else_children = list_from(data.get("else"));
        Action {
            key,
            params,
            enabled: data.get("enabled").map(truthy_json).unwrap_or(true),
            note: data.get("note").and_then(Value::as_str).unwrap_or("").to_string(),
            children: list_from(data.get("children")),
            elifs: list_from(data.get("elif")),
            // files from before the switch had an Else whenever it held blocks
            has_else: data.get("has_else").map(truthy_json).unwrap_or(!else_children.is_empty()),
            else_children,
        }
    }
}

fn list_json(actions: &[Action]) -> Value {
    Value::Array(actions.iter().map(Action::to_json).collect())
}

fn list_from(value: Option<&Value>) -> Vec<Action> {
    value.and_then(Value::as_array).map(|items| items.iter().map(Action::from_json).collect()).unwrap_or_default()
}

fn truthy_json(value: &Value) -> bool {
    match value {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().unwrap_or(0.0) != 0.0,
        Value::String(s) => !s.is_empty(),
        Value::Null => false,
        _ => true,
    }
}

pub fn as_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    }
}

/// A param as text: strings as-is, numbers without a trailing `.0`.
pub fn value_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() && f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", f as i64),
            _ => n.to_string(),
        },
        other => other.to_string(),
    }
}

/// Every action in a tree (else-if branches included), depth first.
pub fn walk<'a>(actions: &'a [Action], out: &mut Vec<&'a Action>) {
    for action in actions {
        out.push(action);
        walk(&action.children, out);
        walk(&action.elifs, out);
        walk(&action.else_children, out);
    }
}

pub fn walk_mut(actions: &mut [Action], visit: &mut dyn FnMut(&mut Action)) {
    for action in actions {
        visit(action);
        walk_mut(&mut action.children, visit);
        walk_mut(&mut action.elifs, visit);
        walk_mut(&mut action.else_children, visit);
    }
}

pub fn count(actions: &[Action]) -> usize {
    actions.iter().map(|a| 1 + count(&a.children) + count(&a.elifs) + count(&a.else_children)).sum()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub name: String,
    pub enabled: bool,
    pub repeat: i64,
    pub interval: i64,
    pub actions: Vec<Action>,
    pub is_function: bool,
    pub has_init: bool,
    pub init_actions: Vec<Action>,
}

impl Group {
    pub fn new(name: &str) -> Self {
        Group {
            name: name.into(),
            enabled: true,
            repeat: -1,
            interval: 1000,
            actions: vec![],
            is_function: false,
            has_init: false,
            init_actions: vec![],
        }
    }

    pub fn function(name: &str) -> Self {
        Group { repeat: 1, interval: 0, is_function: true, ..Group::new(name) }
    }

    pub fn to_json(&self) -> Value {
        let mut data = Map::new();
        data.insert("name".into(), json!(self.name));
        data.insert("enabled".into(), json!(self.enabled));
        data.insert("repeat".into(), json!(self.repeat));
        data.insert("interval".into(), json!(self.interval));
        data.insert("actions".into(), list_json(&self.actions));
        if self.is_function {
            data.insert("kind".into(), json!("function"));
        }
        if self.has_init && !self.is_function {
            data.insert("init".into(), list_json(&self.init_actions));
        }
        Value::Object(data)
    }

    pub fn from_json(data: &Value, name: Option<&str>) -> Group {
        let name = name
            .map(str::to_string)
            .unwrap_or_else(|| data.get("name").map(value_text).unwrap_or_else(|| "Group".into()));
        let mut actions = list_from(data.get("actions"));

        // v1-v3 triggers become the first block of the group
        let mut trigger = data.get("trigger").and_then(Value::as_str).map(str::to_string);
        if trigger.is_none() && data.get("detect_source").map(truthy_json).unwrap_or(false) {
            trigger = Some("image".into());
        }
        if name == LEGACY_LOOP_GROUP {
            trigger = None;
        }
        let region = targets::normalize(data.get("region").unwrap_or(&Value::Null));
        match trigger.as_deref() {
            Some("image") => {
                let mut block = Action::new(
                    "wait_image",
                    vec![
                        json!(data.get("detect_source").map(value_text).unwrap_or_default()),
                        json!(0),
                        json!(data.get("threshold").and_then(as_f64).unwrap_or(0.85)),
                        region,
                    ],
                );
                block.note = tr("was the group's image trigger");
                actions.insert(0, block);
            }
            Some("change") => {
                let mut block = Action::new(
                    "wait_change",
                    vec![region, json!(data.get("change_threshold").and_then(as_f64).unwrap_or(0.02)), json!(0)],
                );
                block.note = tr("was the group's screen-change trigger");
                actions.insert(0, block);
            }
            _ => {}
        }

        let mut has_init = data.get("init").map(Value::is_array).unwrap_or(false);
        let mut init = list_from(data.get("init"));
        // the short-lived Initialize block became the group's own setting
        let mut kept = Vec::with_capacity(actions.len());
        for action in actions {
            if action.key == "once" {
                init.extend(action.children);
                has_init = true;
            } else {
                kept.push(action);
            }
        }
        Group {
            name,
            enabled: data.get("enabled").map(truthy_json).unwrap_or(true),
            repeat: data.get("repeat").and_then(as_f64).map(|v| v as i64).unwrap_or(-1),
            interval: data.get("interval").and_then(as_f64).map(|v| v as i64).unwrap_or(1000),
            actions: kept,
            is_function: data.get("kind").and_then(Value::as_str) == Some("function"),
            has_init,
            init_actions: init,
        }
    }

    /// Initialize's blocks (when on), then the body's.
    pub fn every_list(&self) -> Vec<&Action> {
        let mut out = vec![];
        if self.has_init {
            walk(&self.init_actions, &mut out);
        }
        walk(&self.actions, &mut out);
        out
    }

    pub fn action_count(&self) -> usize {
        count(&self.actions) + if self.has_init { count(&self.init_actions) } else { 0 }
    }

    pub fn runnable(&self) -> bool {
        self.actions.iter().any(|a| a.enabled) || (self.has_init && self.init_actions.iter().any(|a| a.enabled))
    }

    pub fn summary(&self) -> String {
        if self.is_function {
            return crate::i18n::fmt("function, %d action(s)", &[&self.action_count()]);
        }
        let times = if self.repeat < 0 {
            tr("loop forever")
        } else {
            crate::i18n::fmt("x%d", &[&self.repeat])
        };
        crate::i18n::fmt("%s, every %d ms, %d action(s)", &[&times, &self.interval, &self.action_count()])
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct ImageObject {
    pub path: String,
    /// a capture target (see `targets`), `[]` = the block's own area
    pub region: Value,
    /// created by picking a file in a block; removed when no block uses it
    pub auto: bool,
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Slot {
    pub name: String,
    pub groups: Vec<String>,
}

impl Slot {
    /// The slot's name, or its groups when it has none.
    pub fn label(&self) -> String {
        if self.name.trim().is_empty() { self.groups.join(", ") } else { self.name.clone() }
    }
}

#[derive(Clone, Debug, PartialEq, Default)]
pub struct TimeSlot {
    pub start: String,
    pub end: String,
    pub groups: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    pub groups: Vec<Group>,
    pub path: Option<String>,
    /// image objects in file order (name, object)
    pub images: Vec<(String, ImageObject)>,
    pub loadout: Vec<Slot>,
    pub schedule: Vec<TimeSlot>,
    pub schedule_cycle: i64,
}

impl Default for Project {
    fn default() -> Self {
        Project {
            groups: vec![Group::new("Main")],
            path: None,
            images: vec![],
            loadout: vec![],
            schedule: vec![],
            schedule_cycle: schedule::DAY,
        }
    }
}

impl Project {
    pub fn to_json(&self) -> Value {
        let mut data = Map::new();
        data.insert("format".into(), json!("autoclicker"));
        data.insert("version".into(), json!(SCHEMA_VERSION));
        data.insert("groups".into(), Value::Array(self.groups.iter().map(Group::to_json).collect()));
        if !self.images.is_empty() {
            let mut images = Map::new();
            for (name, item) in &self.images {
                let mut object = Map::new();
                object.insert("path".into(), json!(item.path));
                object.insert("region".into(), item.region.clone());
                if item.auto {
                    object.insert("auto".into(), json!(true));
                }
                images.insert(name.clone(), Value::Object(object));
            }
            data.insert("images".into(), Value::Object(images));
        }
        if !self.loadout.is_empty() {
            data.insert(
                "loadout".into(),
                Value::Array(self.loadout.iter().map(|s| json!({"name": s.name, "groups": s.groups})).collect()),
            );
        }
        if !self.schedule.is_empty() {
            data.insert(
                "schedule".into(),
                Value::Array(
                    self.schedule.iter().map(|s| json!({"start": s.start, "end": s.end, "groups": s.groups})).collect(),
                ),
            );
        }
        if self.schedule_cycle != schedule::DAY {
            data.insert("schedule_cycle".into(), json!(self.schedule_cycle));
        }
        Value::Object(data)
    }

    pub fn from_json(data: &Value, path: Option<String>) -> Project {
        let mut groups = vec![];
        if let Some(items) = data.get("groups").and_then(Value::as_array) {
            groups = items.iter().map(|item| Group::from_json(item, None)).collect();
        } else if let Some(map) = data.get("actions_group").and_then(Value::as_object) {
            for (name, item) in map {
                groups.push(Group::from_json(item, Some(name)));
            }
        }
        let mut images = vec![];
        if let Some(map) = data.get("images").and_then(Value::as_object) {
            for (name, item) in map {
                if name.is_empty() || !item.is_object() {
                    continue;
                }
                images.push((
                    name.clone(),
                    ImageObject {
                        path: item.get("path").map(value_text).unwrap_or_default(),
                        region: targets::normalize(item.get("region").unwrap_or(&Value::Null)),
                        auto: item.get("auto").map(truthy_json).unwrap_or(false),
                    },
                ));
            }
        }
        let names = |item: &Value| -> Vec<String> {
            item.get("groups")
                .and_then(Value::as_array)
                .map(|list| list.iter().map(value_text).filter(|n| !n.is_empty()).collect())
                .unwrap_or_default()
        };
        let loadout = data
            .get("loadout")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter(|item| item.is_object())
                    .map(|item| Slot { name: item.get("name").map(value_text).unwrap_or_default(), groups: names(item) })
                    .collect()
            })
            .unwrap_or_default();
        let schedule = data
            .get("schedule")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .filter(|item| item.is_object())
                    .map(|item| TimeSlot {
                        start: schedule::clock(schedule::minutes(&item.get("start").map(value_text).unwrap_or_default())),
                        end: schedule::clock(schedule::minutes(&item.get("end").map(value_text).unwrap_or_default())),
                        groups: names(item),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Project {
            groups,
            path,
            images,
            loadout,
            schedule,
            schedule_cycle: schedule::load_cycle(data.get("schedule_cycle")),
        }
    }

    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.groups.iter().position(|g| g.name == name)
    }

    pub fn unique_name(&self, base: &str) -> String {
        let base = base.trim();
        let base = if base.is_empty() { "Group" } else { base };
        if self.index_of(base).is_none() {
            return base.into();
        }
        (2..).map(|n| format!("{base} {n}")).find(|name| self.index_of(name).is_none()).unwrap()
    }

    pub fn add_group(&mut self, mut group: Group, index: Option<usize>) -> usize {
        group.name = self.unique_name(&group.name);
        match index {
            Some(i) if i <= self.groups.len() => {
                self.groups.insert(i, group);
                i
            }
            _ => {
                self.groups.push(group);
                self.groups.len() - 1
            }
        }
    }

    pub fn remove_group(&mut self, index: usize) -> Group {
        let name = self.groups[index].name.clone();
        for slot in &mut self.loadout {
            slot.groups.retain(|g| *g != name);
        }
        for slot in &mut self.schedule {
            slot.groups.retain(|g| *g != name);
        }
        self.groups.remove(index)
    }

    /// Rename a group (and what points at it); returns the name applied.
    pub fn rename_group(&mut self, index: usize, new: &str) -> String {
        let old = self.groups[index].name.clone();
        let mut new = new.trim().to_string();
        if new.is_empty() || new == old {
            return old;
        }
        if self.index_of(&new).is_some_and(|other| other != index) {
            new = self.unique_name(&new);
        }
        self.groups[index].name = new.clone();
        for slot in &mut self.loadout {
            for g in &mut slot.groups {
                if *g == old {
                    *g = new.clone();
                }
            }
        }
        for slot in &mut self.schedule {
            for g in &mut slot.groups {
                if *g == old {
                    *g = new.clone();
                }
            }
        }
        if self.groups[index].is_function {
            self.for_each_action(&mut |action| {
                if action.key == "call_func" && action.params.first().map(value_text).as_deref() == Some(old.as_str()) {
                    action.params[0] = json!(new.clone());
                }
            });
        }
        new
    }

    pub fn for_each_action(&mut self, visit: &mut dyn FnMut(&mut Action)) {
        for group in &mut self.groups {
            walk_mut(&mut group.init_actions, visit);
            walk_mut(&mut group.actions, visit);
        }
    }

    pub fn all_actions(&self) -> Vec<&Action> {
        let mut out = vec![];
        for group in &self.groups {
            out.extend(group.every_list());
        }
        out
    }

    pub fn action_count(&self) -> usize {
        self.groups.iter().map(Group::action_count).sum()
    }

    // -- image objects ------------------------------------------------
    pub fn image(&self, name: &str) -> Option<&ImageObject> {
        self.images.iter().find(|(n, _)| n == name).map(|(_, item)| item)
    }

    pub fn image_mut(&mut self, name: &str) -> Option<&mut ImageObject> {
        self.images.iter_mut().find(|(n, _)| n == name).map(|(_, item)| item)
    }

    pub fn unique_image_name(&self, base: &str) -> String {
        let cleaned: String = base
            .trim()
            .chars()
            .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        let base = if cleaned.is_empty() { "image".to_string() } else { cleaned };
        if self.image(&base).is_none() {
            return base;
        }
        (2..).map(|n| format!("{base}_{n}")).find(|name| self.image(name).is_none()).unwrap()
    }

    /// How many blocks use each image object (`@name`).
    pub fn image_usage(&self) -> Vec<(String, usize)> {
        let mut usage: Vec<(String, usize)> = self.images.iter().map(|(n, _)| (n.clone(), 0)).collect();
        for action in self.all_actions() {
            for value in &action.params {
                if let Some(name) = value.as_str().and_then(|s| s.strip_prefix('@')) {
                    if let Some(entry) = usage.iter_mut().find(|(n, _)| n == name) {
                        entry.1 += 1;
                    }
                }
            }
        }
        usage
    }

    /// The object for an image file picked in a block: one with the same
    /// file, or a new automatic one (pruned once no block uses it).
    pub fn adopt_image(&mut self, path: &str) -> String {
        if let Some((name, _)) = self.images.iter().find(|(_, item)| item.path == path) {
            return name.clone();
        }
        let base = path.replace('\\', "/");
        let base = base.rsplit('/').next().unwrap_or("image");
        let base = base.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(base);
        let name = self.unique_image_name(base);
        self.images.push((name.clone(), ImageObject { path: path.into(), region: json!([]), auto: true }));
        name
    }

    pub fn prune_images(&mut self) -> Vec<String> {
        let usage = self.image_usage();
        let gone: Vec<String> = self
            .images
            .iter()
            .filter(|(name, item)| item.auto && usage.iter().any(|(n, c)| n == name && *c == 0))
            .map(|(name, _)| name.clone())
            .collect();
        self.images.retain(|(name, _)| !gone.contains(name));
        gone
    }

    pub fn rename_image(&mut self, old: &str, new: &str) -> String {
        if self.image(old).is_none() {
            return old.into();
        }
        let cleaned: String = new
            .trim()
            .chars()
            .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
            .collect();
        if cleaned.is_empty() || cleaned == old {
            return old.into();
        }
        let new = if self.image(&cleaned).is_some() { self.unique_image_name(&cleaned) } else { cleaned };
        for (name, _) in &mut self.images {
            if name == old {
                *name = new.clone();
            }
        }
        let (from, to) = (format!("@{old}"), format!("@{new}"));
        self.for_each_action(&mut |action| {
            for value in &mut action.params {
                if value.as_str() == Some(from.as_str()) {
                    *value = json!(to.clone());
                }
            }
        });
        new
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_migrations() {
        let data = json!({"groups": [{"name": "main", "repeat": 3, "interval": 0, "actions": [
            {"action": "once", "params": [], "children": [{"action": "add_var", "params": ["n", -2]}]},
            {"action": "if_var", "params": ["n", ">=", "1"], "else": [{"action": "noop", "params": []}]}
        ]}], "schedule": [{"start": "7:5", "end": "x", "groups": ["main", ""]}], "schedule_cycle": 60});
        let project = Project::from_json(&data, None);
        let group = &project.groups[0];
        assert!(group.has_init);
        assert_eq!(group.init_actions[0].key, "calc");
        assert_eq!(group.init_actions[0].params, vec![json!("n"), json!("n"), json!("-"), json!("2")]);
        assert!(group.actions[0].has_else, "old files: Else whenever it holds blocks");
        assert_eq!(project.schedule[0].start, "07:05");
        assert_eq!(project.schedule[0].groups, vec!["main".to_string()]);
        let again = Project::from_json(&project.to_json(), None);
        assert_eq!(again, project);
        assert_eq!(again.schedule_cycle, 60);
    }

    #[test]
    fn images_adopt_prune_rename() {
        let mut project = Project::default();
        let name = project.adopt_image(r"C:\x\coin.png");
        assert_eq!(name, "coin");
        assert_eq!(project.adopt_image(r"C:\x\coin.png"), "coin");
        project.groups[0].actions.push(Action::new("wait_image", vec![json!("@coin")]));
        assert_eq!(project.image_usage(), vec![("coin".to_string(), 1)]);
        assert_eq!(project.rename_image("coin", "gold coin"), "gold_coin");
        assert_eq!(project.groups[0].actions[0].params[0], json!("@gold_coin"));
        project.groups[0].actions.clear();
        assert_eq!(project.prune_images(), vec!["gold_coin".to_string()]);
    }
}
