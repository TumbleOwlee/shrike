use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Debug, Default)]
pub struct ConfigFile {
    pub project: Option<ProjectSection>,
    #[serde(default, flatten)]
    pub profiles: IndexMap<String, ProfileSection>,
}

#[derive(Serialize, Deserialize, Debug, Default)]
pub struct ProjectSection {
    pub pattern: Option<String>,
    pub profile: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Default)]
pub struct ProfileSection {
    pub image: Option<String>,
    pub dockerfile: Option<String>,
    pub platform: Option<String>,
    pub env: Option<Vec<String>>,
    pub ports: Option<Vec<String>>,
    pub volumes: Option<Vec<String>>,
    pub user: Option<String>,
    pub setup: Option<String>,
    #[serde(default, flatten)]
    pub aliases: IndexMap<String, AliasConfig>,
}

#[derive(Serialize, Deserialize, Debug, Default, Clone)]
pub struct AliasConfig {
    pub cmd: Option<String>,
    pub desc: Option<String>,
    pub workdir: Option<String>,
    pub env: Option<Vec<String>>,
    pub pipeline: Option<Vec<String>>,
    pub user: Option<String>,
    pub interactive: Option<bool>,
    pub hidden: Option<bool>,
}
