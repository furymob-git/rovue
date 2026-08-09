use crate::parser::ProjectParser;
use crate::{Result, RovueError};
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

pub struct ProjectBuilder;

impl ProjectBuilder {
    pub fn build(source_dir: &Path, output_file: &Path, is_place: bool) -> Result<()> {
        let dom = ProjectParser::parse_directory(source_dir)?;
        let file = File::create(output_file)?;
        let mut writer = BufWriter::new(file);

        if is_place {
            rbx_binary::encode(&dom.weak_dom, &[dom.weak_dom.root_ref()], &mut writer)
                .map_err(|e| RovueError::BuildError(format!("{:?}", e)))?;
        } else {
            rbx_binary::encode(&dom.weak_dom, &[dom.weak_dom.root_ref()], &mut writer)
                .map_err(|e| RovueError::BuildError(format!("{:?}", e)))?;
        }

        Ok(())
    }
}
