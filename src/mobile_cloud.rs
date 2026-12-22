// Profiles are siblings, never nested inside a library that could be backed up.
// Store only the opaque folder name: the iOS app container may move on upgrade.
use crate::{native_sync::{self,Action},store::{Store,Result,DATABASE},portable_fs};
use serde::Deserialize;
use serde_json::{json,Value};
use std::{fs,path::{Path,PathBuf},sync::Mutex,io::Write};
use uuid::Uuid;

const LOCAL:&str="original";
const POINTER:&str=".wenjian-active";
const PREFIX:&str="wenjian-copy-";

#[derive(Deserialize)]
#[serde(tag="operation",rename_all="snake_case",deny_unknown_fields)]
enum Command {
    Connect{account:String,password:String}, Check, Push, Pull,
    Review, PullVersion{id:String}, Forget,
    Switch{profile:String}, Status,
}

fn parent(base:&Path)->Result<&Path>{ base.parent().ok_or("无法访问本机资料位置。".into()) }
fn valid_name(name:&str)->bool {
    name.strip_prefix(PREFIX).is_some_and(|s|s.len()==32 && s.bytes().all(|b|b.is_ascii_hexdigit()))
}
pub fn key(base:&Path,current:&Path)->String{
    if current==base {LOCAL.into()} else {current.file_name().unwrap_or_default().to_string_lossy().into_owned()}
}
fn resolve(base:&Path,name:&str)->Result<PathBuf>{
    if name==LOCAL {
        if !base.join(DATABASE).is_file(){return Err("本机原资料库不可用。".into())}
        return Ok(base.to_owned());
    }
    if !valid_name(name) {return Err("请选择已有的本机资料库。".into());}
    let path=parent(base)?.join(name);
    if !path.symlink_metadata()?.is_dir() || !path.join(DATABASE).symlink_metadata()?.is_file(){
        return Err("找不到完整的资料副本。".into())
    }
    Ok(path)
}
pub fn selected(base:&Path)->Result<PathBuf>{
    let pointer=base.join(POINTER);
    if !pointer.try_exists()? {return Ok(base.to_owned());}
    let name=fs::read_to_string(pointer)?;
    resolve(base,&name)
}
fn switch(base:&Path,store:&mut Store,name:&str)->Result<()>{
    if key(base,store.root())==name {return Ok(());}
    let next=Store::open(&resolve(base,name)?)?;
    let tmp=base.join(format!(".active-{}",Uuid::new_v4()));
    let mut file=portable_fs::private_file(&tmp)?;
    file.write_all(name.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp,base.join(POINTER))?;
    *store=next;
    Ok(())
}

#[derive(Default)]
pub struct Connection { state:Mutex<State> }
#[derive(Default)]
struct State { busy:bool, last:Value }
impl Connection {
    pub fn handle(self:&std::sync::Arc<Self>,base:&Path,store:&Mutex<Store>,bytes:&[u8],expected:&str)->Result<Value>{
        let command:Command=serde_json::from_slice(bytes)?;
        let mut state=self.state.lock().map_err(|_|"同步状态不可用。")?;
        let mut library=store.lock().map_err(|_|"本机资料库不可用。")?;
        let current=key(base,library.root());
        if expected!=current {return Err("资料库已切换，请重新打开界面。".into());}
        if matches!(command,Command::Status) {
            let mut copies=vec![];
            for file in fs::read_dir(parent(base)?)?.flatten(){
                let name=file.file_name().to_string_lossy().into_owned();
                if valid_name(&name) && resolve(base,&name).is_ok() {
                    let created=file.metadata().ok().and_then(|m|m.created().ok().or_else(||m.modified().ok()))
                        .and_then(|t|t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d|d.as_secs());
                    copies.push((created,name));
                }
            }
            copies.sort_by(|a,b|b.cmp(a));
            return Ok(json!({"busy":state.busy,"result":state.last,"copies":copies,"current":current}));
        }
        if state.busy{return Err("坚果云正在处理上一次操作。".into());}
        if let Command::Switch{profile}=command {
            switch(base,&mut library,&profile)?;
            state.last=Value::Null;
            return Ok(json!({"reload":true}));
        }
        let root=library.root().to_owned();
        let destination=parent(base)?.join(format!("{PREFIX}{}",Uuid::new_v4().simple()));
        let shared=self.clone();
        state.busy=true;
        state.last=Value::Null;
        let worker=std::thread::Builder::new().name("wenjian-cloud".into()).spawn(move||{
            let result=std::panic::catch_unwind(||operate(root,command,destination))
                .unwrap_or_else(|_|Err("同步意外中断，本机资料已保留。".into()));
            if let Ok(mut lock)=shared.state.lock(){
                lock.busy=false;
                lock.last=result.unwrap_or_else(|e|json!({"error":e.to_string()}));
            }
        });
        if let Err(e)=worker{state.busy=false;return Err(e.into());}
        Ok(json!({"busy":true}))
    }
}

fn operate(root:PathBuf,command:Command,destination:PathBuf)->Result<Value>{
    let task=match command {
        Command::Connect{account,password}=>native_sync::connect_new(root,account,password)?,
        Command::Forget=>{native_sync::forget_saved()?;return Ok(json!({"message":"已清除连接。"}))},
        other=>{
            let action=match other{
                Command::Check=>Action::Check,
                Command::Review=>Action::Review,
                Command::Push=>Action::Push,
                Command::Pull=>Action::Pull(destination),
                Command::PullVersion{id}=>Action::PullVersion(destination,id),
                _=>return Err("不支持此操作。".into())
            };
            native_sync::connect_saved(root,action)?
        }
    };
    let report=task.recv()??;
    let versions=report.versions.unwrap_or_default().into_iter().map(|item|
        json!({"id":item.id,"books":item.books,"base":item.matches_local_base})).collect::<Vec<_>>();
    let profile=report.downloaded.as_deref().and_then(Path::file_name).and_then(|v|v.to_str());
    Ok(json!({"message":report.message,"downloaded":profile,"versions":versions}))
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn mobile_switch_preserves_original_and_refuses_stale_session() -> Result<()> {
        let session=std::env::temp_dir().join(format!("wenjian-mobile-test-{}",Uuid::new_v4()));
        let base=session.join("first/library");
        let name=format!("{PREFIX}{}",Uuid::new_v4().simple());
        let other=base.parent().unwrap().join(&name);
        let store=Mutex::new(Store::open(&base)?);
        let book=store.lock().unwrap().import_book(Path::new("tests/fixtures/reading.epub"))?;
        store.lock().unwrap().draft(&book,"原库未提交的正文")?;
        let copy=Store::open(&other)?;
        copy.import_book(Path::new("tests/fixtures/reading.pdf"))?;
        drop(copy);
        assert_eq!(selected(&base)?,base);
        let handle=std::sync::Arc::new(Connection::default());
        let status=br#"{"operation":"status"}"#;
        assert_eq!(handle.handle(&base,&store,status,LOCAL)?["copies"].as_array().unwrap().len(),1);
        let change=serde_json::to_vec(&json!({"operation":"switch","profile":name}))?;
        assert!(handle.handle(&base,&store,&change,LOCAL)?["reload"].as_bool().unwrap());
        assert!(handle.handle(&base,&store,status,LOCAL).is_err());
        assert_eq!(selected(&base)?,other);
        assert!(resolve(&base,"../first").is_err());
        assert_eq!(store.lock().unwrap().books()?.len(),1);
        drop(store);
        fs::rename(session.join("first"),session.join("moved"))?;
        let base=session.join("moved/library");
        let mut store=Store::open(&selected(&base)?)?;
        assert_eq!(key(&base,store.root()),name);
        switch(&base,&mut store,LOCAL)?;
        assert_eq!(store.default_board(&book)?.body,"原库未提交的正文");
        assert_eq!(selected(&base)?,base);
        drop(store);
        fs::remove_dir_all(session)?;
        Ok(())
    }
}
