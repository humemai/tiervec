//! The baseline: the same table with the vectors and no vector index. Writes go to the table and a search returns nothing, so what this
//! run costs is the database and the benchmark themselves; every other engine's figures minus these are what its index adds.
use crate::db::{self, Change};
use crate::engine::{Config, Engine, Filter, Opened};
use bakeoff_stream::Res;
use serde_json::{Value, json};

pub struct NoIndex {
    w: rusqlite::Connection,
}
impl NoIndex {
    pub fn open(cfg: &Config) -> Res<(NoIndex, Opened)> {
        let w = db::open(&db::file(&cfg.dir), cfg.sync, true)?;
        let source = "none".into();
        Ok((
            NoIndex { w },
            Opened {
                source,
                replayed: 0,
            },
        ))
    }
}
impl Engine for NoIndex {
    fn update_in_place(&self) -> &'static str {
        "n/a"
    }
    fn search_beside_writer(&mut self, _: &[Change], _: &[f32]) -> Res<&'static str> {
        Ok("n/a")
    }
    fn write(&mut self, changes: &[Change]) -> Res<()> {
        db::transaction(&self.w, changes)
    }
    fn search(&mut self, _: &[f32], _: usize, _: f64) -> Res<Vec<u64>> {
        Ok(Vec::new())
    }
    fn search_filtered(
        &mut self,
        _: &[f32],
        _: usize,
        _: f64,
        _: u32,
        _: f64,
        _: Filter,
    ) -> Res<Vec<u64>> {
        Ok(Vec::new())
    }
    fn filters(&self) -> Vec<Filter> {
        Vec::new()
    }
    fn effort_grid(&self) -> Vec<f64> {
        vec![0.0]
    }
    fn start_build(&mut self) -> Res<()> {
        Ok(())
    }
    fn build_step(&mut self) -> Res<bool> {
        Ok(true)
    }
    fn pending(&mut self) -> Res<u64> {
        Ok(0)
    }
    fn settle(&mut self) -> Res<()> {
        Ok(())
    }
    fn close(&mut self) -> Res<Value> {
        Ok(json!({}))
    }
    fn write_rolled_back(&mut self, _: &[Change]) -> Res<()> {
        Ok(())
    }
    fn stats(&mut self) -> Res<Value> {
        Ok(json!({}))
    }
    fn files_bytes(&self) -> u64 {
        0
    }
}
