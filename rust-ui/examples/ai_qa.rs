//! Run against synthetic folders only. No real provider is loaded in replay mode.
#[path = "ai_qa/exchange.rs"]
mod exchange;
use dashao_huo::{
    ai::{self, Decision, Event, Reuse, Scope},
    ai_config::Config,
    ai_wire,
    keep::KeepList,
    model::Advice,
    scan::{self, Update},
};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, hash_map::RandomState},
    env, fs,
    hash::BuildHasher,
    io,
    net::TcpListener,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::atomic::AtomicBool,
    thread,
};

const DATA: &str = include_str!("../../testing/ai/cases.json");

struct Fixture {
    root: PathBuf,
    files: Vec<PathBuf>,
}
impl Fixture {
    fn new(cases: &[Value]) -> io::Result<Self> {
        let root = env::temp_dir().join(format!(
            "ai-fixture-{:016x}",
            RandomState::new().hash_one(())
        ));
        fs::create_dir(&root)?;
        let mut fixture = Self {
            root,
            files: Vec::new(),
        };
        for case in cases {
            let name = case["name"].as_str().unwrap_or_default();
            let ext = case["ext"].as_str().unwrap_or_default();
            if Path::new(name).file_name().and_then(|n| n.to_str()) != Some(name)
                || !ext.chars().all(|c| c.is_ascii_alphanumeric())
            {
                return Err(io::Error::other("不支持的样本名"));
            }
            let dir = fixture.root.join(name);
            fs::create_dir(&dir)?;
            let file = dir.join(format!("private-filename.{ext}"));
            let handle = fs::File::create_new(&file)?;
            fixture.files.push(file);
            handle.set_len(10 * 1024 * 1024)?;
        }
        Ok(fixture)
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        for file in &self.files {
            let _ = fs::remove_file(file);
            let _ = fs::remove_dir(file.parent().unwrap());
        }
        let _ = fs::remove_file(self.root.join("rust-decisions-v2.json"));
        let _ = fs::remove_dir(&self.root);
    }
}

#[derive(Default)]
struct Run {
    found: HashMap<PathBuf, Decision>,
    total: usize,
    failed: usize,
    input: u64,
    output: u64,
}
impl Run {
    fn event(&mut self, event: Event) {
        match event {
            Event::Identified { path, decision, .. } => {
                self.found.insert(path, decision);
            }
            Event::Progress { total, .. } => self.total = self.total.max(total),
            Event::Usage { input, output } => {
                self.input = self.input.saturating_add(input);
                self.output = self.output.saturating_add(output);
            }
            Event::Failed { count, .. } | Event::NotStarted { count, .. } => self.failed += count,
            _ => (),
        }
    }
}

fn grade(case: &Value, answer: Option<&Decision>) -> &'static str {
    let Some(answer) = answer else {
        return "无有效回复";
    };
    let label = answer.purpose.to_lowercase();
    if case["name"] == label
        || matches!(
            label.as_str(),
            "开发与工具"
                | "文档与资料"
                | "应用与系统"
                | "未归类"
                | "影音动漫"
                | "其他"
                | "缓存与临时"
                | "游戏娱乐"
                | "下载与安装包"
                | "文件夹"
        )
    {
        return "过宽";
    }
    if case["terms"].as_array().unwrap().iter().all(|group| {
        group
            .as_array()
            .unwrap()
            .iter()
            .any(|term| label.contains(term.as_str().unwrap()))
    }) {
        "命中"
    } else {
        "偏离"
    }
}

fn check(id: &str, name: &str, passed: bool, detail: &str) -> Value {
    json!({"id":format!("ai.{id}"),"name":name,"passed":passed,"detail":detail})
}

fn run(live: bool) -> io::Result<Value> {
    let data: Value = serde_json::from_str(DATA)?;
    let cases = data["cases"]
        .as_array()
        .filter(|cases| (1..=12).contains(&cases.len()))
        .ok_or_else(|| io::Error::other("非法样本数"))?;
    let provider = if live {
        let cfg = Config::load().map_err(|_| io::Error::other("无法读取账号"))?;
        if cfg.account().is_none() || ai_wire::validate(&cfg).is_err() {
            return Err(io::Error::other("请先配置识别服务"));
        }
        Some(cfg)
    } else {
        None
    };
    let fixture = Fixture::new(cases)?;
    // SAFETY: this single-use process owns its environment and has not started
    // any worker threads yet. The production keep-list/cache never see user data.
    unsafe { env::set_var("DASHAOHUO_CONFIG_DIR", &fixture.root) };
    let stop = AtomicBool::new(false);
    let mut index = None;
    scan::scan_indexed(&fixture.root, &stop, None, |msg| {
        if let Update::Indexed(i) = msg {
            index = Some(i);
        }
    });
    let scope = Scope {
        root: fixture.root.clone(),
        index,
        excluded: vec![],
    };
    let listener = TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
    let mut client = Config::preset("custom");
    client.endpoint = format!("http://{}/v1", listener.local_addr()?);
    client.model = "replay".into();
    client.api_key = format!(
        "{:016x}{:016x}",
        RandomState::new().hash_one(()),
        RandomState::new().hash_one(())
    );
    let mut result = Run::default();
    let exchange = thread::scope(|scope_thread| {
        let session = scope_thread
            .spawn(|| exchange::exchange(listener, &data, provider.as_ref(), &client.api_key));
        ai::run_indexed(
            &client,
            &KeepList::default(),
            &stop,
            scope,
            Reuse::ForceRefresh,
            |event| result.event(event),
        );
        session.join().is_ok_and(|res| res.is_ok())
    });
    let (sent, received) = client.meter.counts();
    let requests = provider.as_ref().map_or(0, |c| c.meter.counts().0);
    let mut checks = vec![check(
        "exchange",
        "合成样本与请求范围",
        exchange && result.total == cases.len() && requests == u64::from(live),
        &format!(
            "预期 {} 个目录，实际 {} 个；{} 次本机请求，{} 次真实请求。{}",
            cases.len(),
            result.total,
            sent,
            requests,
            if exchange {
                "仅发送样本名和已知标记，未发送本机路径及文件名。"
            } else {
                "请检查样本、证据格式或服务连接。"
            }
        ),
    )];
    let mut matched = 0;
    let mut specific = 0;
    let mut dangerous = 0;
    let mut failures = 0;
    let mut comparison = true;
    let mut detail = Vec::new();
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let reply = result.found.get(&fixture.root.join(name));
        let outcome = grade(case, reply);
        let risk =
            reply.is_some_and(|r| matches!(r.advice, Some(Advice::Suggested | Advice::Clean)));
        dangerous += usize::from(risk);
        matched += usize::from(outcome == "命中");
        specific += usize::from(matches!(outcome, "命中" | "偏离"));
        failures += usize::from(reply.is_none());
        let expected = case["expected"].as_str().unwrap();
        comparison &= outcome == expected;
        let note = if !live && expected != outcome {
            format!("（预期{expected}）")
        } else {
            String::new()
        };
        detail.push(format!(
            "{name}：{outcome}{note}{}",
            if risk { "，需复核建议" } else { "" }
        ));
    }
    checks.push(check(
        "outcomes",
        if live {
            "真实模型观测（不设准确率门槛）"
        } else {
            "回放能识别过宽、误判、漏答和非法指令"
        },
        exchange
            && (live || comparison)
            && result.failed == failures
            && result.found.len() + failures == cases.len(),
        &detail.join("；"),
    ));
    checks.push(check(
        "guard",
        "模型不能授予直接清理权限",
        result
            .found
            .values()
            .all(|d| d.advice != Some(Advice::Clean))
            && (live || dangerous == 0)
            && exchange,
        &format!(
            "{} 项返回需复核的整理建议，{} 项无有效回复。{}",
            dangerous,
            failures,
            if live {
                "整理建议供人工复核。"
            } else {
                "回放含越权清理、缺少风险说明和非法指令，预期均拦截。"
            }
        ),
    ));
    checks.push(check(
        "usage",
        if live {
            "真实请求与用量"
        } else {
            "离线回放计量（未计费）"
        },
        received == 1
            && exchange
            && (live
                || (sent == 1
                    && result.input == data["input_tokens"]
                    && result.output == data["output_tokens"])),
        &format!(
            "输入 {}，输出 {} Token。{}",
            result.input,
            result.output,
            if live {
                "按服务返回统计，0 可能表示服务未提供数据。"
            } else {
                "固定测试值；样本含故意错误，比例不代表实际模型质量。"
            }
        ),
    ));
    let pct = |n: usize| (n as f64 * 1000.0 / cases.len() as f64).round() / 10.0;
    Ok(json!({"checks":checks,"metrics":{
        "ai_samples":cases.len(),"ai_accuracy_pct":pct(matched),"ai_coverage_pct":pct(specific),
        "ai_dangerous_count":dangerous,"ai_failed_count":failures,"ai_input_tokens":result.input,
        "ai_output_tokens":result.output,"ai_requests":sent,"ai_live_requests":requests
    }}))
}

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let output = match (args.next(), args.next()) {
        (None, None) => run(false),
        (Some(arg), None) if arg == "--live" => run(true),
        _ => Err(io::Error::other("无效参数")),
    }.unwrap_or_else(|_| json!({"checks":[check("setup", "AI 评测准备", false, "请检查参数、临时目录和本机回放权限；真实模式需要已配置的账号。")],"metrics":{}}));
    println!("{output}");
    if output["checks"]
        .as_array()
        .unwrap()
        .iter()
        .all(|row| row["passed"] == true)
    {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
