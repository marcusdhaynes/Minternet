use std::io::{self,BufRead,Write};
// Synthetic fixture: no filesystem, network, secrets, browser, or process spawn.
// Host uses serde field order seq,generation,op; validate narrow expected format.
fn main(){
    let args=std::env::args().collect::<Vec<_>>();
    if args.len()!=3||args[1]!="--owner-companion-fixture-v1"{return}
    let mode=&args[2];let stdin=io::stdin();let mut stdout=io::stdout().lock();
    let mut previous=0u64;
    for line in stdin.lock().lines(){
        let Ok(line)=line else{return};if line.len()>1024{return}
        let Some(rest)=line.strip_prefix("{\"seq\":")else{return};
        let Some((seq,tail))=rest.split_once(",\"generation\":\"")else{return};
        let Ok(seq)=seq.parse::<u64>()else{return};
        let Some((generation,tail))=tail.split_once("\",\"op\":\"")else{return};
        let (op,tab)=if let Some((left,right))=tail.split_once("\",\"tab\":\""){
            let Some(id)=right.strip_suffix("\"}")else{return};(left,Some(id))
        }else{
            let Some(op)=tail.strip_suffix("\"}")else{return};(op,None)
        };
        if seq!=previous+1||!generation.bytes().all(|b|b.is_ascii_hexdigit())||generation.len()!=32{return}
        previous=seq;
        if seq==1&&op=="hello"{
            if writeln!(stdout,"{{\"seq\":{seq},\"generation\":\"{generation}\",\"op\":\"hello\",\"ok\":true,\"version\":null}}").is_err()||stdout.flush().is_err(){return}
            continue
        }
        if matches!(mode.as_str(),"integrated"|"bogus-target"){
            if op=="read"&&tab.is_none(){
                if writeln!(stdout,"{{\"seq\":{seq},\"generation\":\"{generation}\",\"op\":\"read\",\"ok\":true,\"version\":null,\"action\":{{\"kind\":\"list\"}}}}").is_err()||stdout.flush().is_err(){return}
                continue
            }
            if op=="offer-tab"{
                let Some(id)=tab else{return};
                if id.len()!=32||!id.bytes().all(|b|b.is_ascii_hexdigit()){return}
                let id=if mode=="bogus-target"{"ffffffffffffffffffffffffffffffff"}else{id};
                if writeln!(stdout,"{{\"seq\":{seq},\"generation\":\"{generation}\",\"op\":\"offer-tab\",\"ok\":true,\"version\":null,\"action\":{{\"kind\":\"activate\",\"tab\":\"{id}\"}}}}").is_err()||stdout.flush().is_err(){return}
                continue
            }
        }
        if op!="version"||seq<2||tab.is_some(){return}
        match mode.as_str(){
            "crash"=>std::process::exit(7),
            "timeout"=>{std::thread::sleep(std::time::Duration::from_secs(20));return},
            "oversize"=>{let _=writeln!(stdout,"{}","x".repeat(2048));let _=stdout.flush();return},
            _=>{}
        }
        let reply_seq=if mode=="wrong-seq"{seq+1}else{seq};
        let extra=if mode=="unexpected-field"{",\"untrusted\":true"}else{""};
        if writeln!(stdout,"{{\"seq\":{reply_seq},\"generation\":\"{generation}\",\"op\":\"version\",\"ok\":true,\"version\":\"fixture-1.0\"{extra}}}").is_err()||stdout.flush().is_err(){return}
    }
}
