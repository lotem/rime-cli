use anyhow::bail;
use std::fmt;
use std::str::FromStr;

#[derive(Debug, Clone, Eq, Hash, PartialEq)]
pub struct 配方名片 {
    pub 方家: String,
    pub 名字: String,
    pub 版本: Option<String>,
}

impl fmt::Display for 配方名片 {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}/{}", self.方家, self.名字)?;
        if let Some(版本) = &self.版本 {
            write!(f, "@{}", 版本)?;
        }
        Ok(())
    }
}

impl FromStr for 配方名片 {
    type Err = anyhow::Error;

    /// 嚴格解析 `owner/repo[@branch]` 配方名片 (簡寫映射由 `catalog.toml` 負責)
    fn from_str(source: &str) -> Result<Self, Self::Err> {
        let 文本 = source.trim();
        if 文本.is_empty() {
            bail!("配方名片不能爲空");
        }
        let (全名, 版本) = match 文本.split_once('@') {
            Some((全名, 版本)) => {
                let 版本 = 版本.trim();
                if 版本.is_empty() {
                    bail!("無效的配方名片 [{}]: `@` 後缺少分支或版本名", source);
                }
                (全名.trim(), Some(版本.to_owned()))
            }
            None => (文本, None),
        };
        let Some((方家, 名字)) = 全名.split_once('/') else {
            bail!(
                "無效的配方名片 [{}]: 必須使用 owner/repo[@branch] 格式 (若爲簡寫請先在 catalog.toml 中定義)",
                source
            );
        };
        let 方家 = 方家.trim();
        let 名字 = 名字.trim();
        if 方家.is_empty()
            || 名字.is_empty()
            || 名字.contains('/')
            || 方家.contains('\\')
            || 名字.contains('\\')
            || 方家.contains("..")
            || 名字.contains("..")
        {
            bail!(
                "無效的配方名片 [{}]: 必須使用 owner/repo[@branch] 格式",
                source
            );
        }
        Ok(Self {
            方家: 方家.to_owned(),
            名字: 名字.to_owned(),
            版本,
        })
    }
}

impl TryFrom<&str> for 配方名片 {
    type Error = anyhow::Error;

    fn try_from(source: &str) -> Result<Self, Self::Error> {
        source.parse()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use claims::{assert_err, assert_ok};

    #[test]
    fn 測試配方名片_姓名全不帶版本() {
        let 配方: 配方名片 = assert_ok!("lotem/rime-zhengma".parse());
        assert_eq!(配方.方家, "lotem");
        assert_eq!(配方.名字, "rime-zhengma");
        assert_eq!(配方.版本, None);
    }

    #[test]
    fn 測試配方名片_姓名全帶版本() {
        let 配方: 配方名片 = assert_ok!("lotem/rime-octagram-data@hant".parse());
        assert_eq!(配方.方家, "lotem");
        assert_eq!(配方.名字, "rime-octagram-data");
        assert_eq!(配方.版本, Some("hant".to_owned()));
    }

    #[test]
    fn 測試配方名片_非_rime_前綴與帶斜槓分支() {
        let 東風破: 配方名片 = assert_ok!("rime/plum".parse());
        assert_eq!(東風破.方家, "rime");
        assert_eq!(東風破.名字, "plum");
        assert_eq!(東風破.版本, None);

        let 分支: 配方名片 = assert_ok!("rime/rime-combo-pinyin@v2".parse());
        assert_eq!(分支.方家, "rime");
        assert_eq!(分支.名字, "rime-combo-pinyin");
        assert_eq!(分支.版本, Some("v2".to_owned()));
    }

    #[test]
    fn 測試配方名片_拒絕缺少方家的裸名與非法格式() {
        assert_err!("luna-pinyin".parse::<配方名片>());
        assert_err!("rime-luna-pinyin".parse::<配方名片>());
        assert_err!("bopomofo@master".parse::<配方名片>());
        assert_err!("".parse::<配方名片>());
        assert_err!("rime/".parse::<配方名片>());
        assert_err!("/rime-prelude".parse::<配方名片>());
        assert_err!("a/b/c".parse::<配方名片>());
        assert_err!("rime/rime-prelude@".parse::<配方名片>());
        assert_err!("../evil/repo".parse::<配方名片>());
    }
}
