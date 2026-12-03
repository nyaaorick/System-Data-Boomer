use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

struct Client {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next_id: u32,
}

impl Client {
    fn send(&mut self, msg: Value) {
        writeln!(self.input, "{msg}").unwrap();
        self.input.flush().unwrap();
    }

    fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        self.send(json!({"jsonrpc":"2.0","id":self.next_id,"method":method,"params":params}));
        let mut line = String::new();
        self.output.read_line(&mut line).unwrap();
        let response: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(response["jsonrpc"], "2.0");
        assert_eq!(response["id"], self.next_id);
        response
    }

    fn call(&mut self, name: &str, args: Value) -> Value {
        self.request("tools/call", json!({"name":name,"arguments":args}))
    }
}

#[test]
fn cleanup_over_stdio() {
    let fixture = tempfile::tempdir().unwrap();
    let root = fixture.path().canonicalize().unwrap();
    let home = root.join("home");
    let cache = home.join("Library/Caches");
    let trash = home.join(".Trash");
    let selected = cache.join("selected");
    let unselected = cache.join("unselected");
    for dir in [&cache, &trash, &root.join("system")] {
        fs::create_dir_all(dir).unwrap();
    }
    fs::write(&selected, b"selected cache").unwrap();
    fs::write(&unselected, b"keep").unwrap();

    // A deep subtree exceeds this child's descriptor limit even as root.
    // Accessible siblings can still be cleaned, giving a real partial outcome.
    let build_cache = home.join(".gradle/caches/build-cache-1");
    let mut deep = build_cache.clone();
    for _ in 0..80 {
        deep.push("d");
    }
    fs::create_dir_all(build_cache.join("d")).unwrap();
    fs::write(build_cache.join("shallow"), vec![0; 8192]).unwrap();

    let mut child = Command::new("sh")
        .args([
            "-c",
            r#"ulimit -n 64 && exec "$0""#,
            env!("CARGO_BIN_EXE_cleaner-mcp"),
        ])
        .env("CLEANER_FIXTURE_ROOT", &root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut client = Client {
        input: child.stdin.take().unwrap(),
        output: BufReader::new(child.stdout.take().unwrap()),
        child,
        next_id: 0,
    };
    let init = client.request(
        "initialize",
        json!({"protocolVersion":"2025-06-18",
        "capabilities":{},"clientInfo":{"name":"fixture","version":"1"}}),
    );
    assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
    assert!(init["result"]["capabilities"]["tools"].is_object());
    assert!(client.request("tools/list", json!({}))["error"].is_object());
    client.send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    let tools = client.request("tools/list", json!({}));
    let names: Vec<_> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["scan", "preview", "execute"]);

    let scan = client.call("scan", json!({}));
    let rows = scan["result"]["structuredContent"]["candidates"]
        .as_array()
        .unwrap();
    let find = |path: &std::path::Path| {
        rows.iter()
            .find(|row| row["displayPath"] == path.to_str().unwrap())
            .unwrap()["id"]
            .clone()
    };
    let child_id = find(&selected);
    let cache_id = find(&build_cache);
    assert!(child_id.is_string());
    let protected = find(&home.join("Library/Messages"));
    assert_eq!(
        client.call("preview", json!({"ids":[protected]}))["result"]["isError"],
        true
    );
    assert!(
        client.call("preview", json!({"ids":[child_id],"path":unselected}))["error"].is_object()
    );

    let review = client.call("preview", json!({"ids":[child_id]}));
    let review = &review["result"]["structuredContent"];
    assert_eq!(review["targets"][0]["id"], child_id);
    assert_eq!(review["mode"], "trash");
    assert_eq!(review["requiredConfirmations"], json!({}));
    let mut approval =
        json!({"previewId":review["previewId"],"confirmed":false,"confirmations":{}});
    assert!(client.call("execute", approval.clone())["error"].is_object());
    assert!(selected.exists());
    approval["confirmed"] = json!(true);
    let moved = client.call("execute", approval.clone());
    assert_eq!(
        moved["result"]["structuredContent"]["outcomes"][0]["status"],
        "completed"
    );
    assert_eq!(moved["result"]["isError"], false);
    assert_eq!(client.call("execute", approval)["result"]["isError"], true);
    assert!(!selected.exists());
    assert_eq!(fs::read(trash.join("selected")).unwrap(), b"selected cache");
    assert_eq!(fs::read(unselected).unwrap(), b"keep");

    let review = client.call("preview", json!({"ids":[cache_id],"mode":"permanent"}));
    let review = &review["result"]["structuredContent"];
    assert_eq!(
        review["requiredConfirmations"][cache_id.as_str().unwrap()],
        true
    );
    let denied = client.call(
        "execute",
        json!({"previewId":review["previewId"],"confirmed":true,"confirmations":{}}),
    );
    assert_eq!(denied["result"]["isError"], true);
    assert!(build_cache.join("shallow").exists());
    let review = client.call("preview", json!({"ids":[cache_id],"mode":"permanent"}));
    let review = &review["result"]["structuredContent"];
    fs::create_dir_all(&deep).unwrap();
    fs::write(deep.join("keep"), b"unreachable cache").unwrap();
    let partial = client.call(
        "execute",
        json!({"previewId":review["previewId"],"confirmed":true,
        "confirmations":review["requiredConfirmations"]}),
    );
    let result = &partial["result"];
    assert_eq!(result["isError"], true);
    assert_eq!(
        serde_json::from_str::<Value>(result["content"][0]["text"].as_str().unwrap()).unwrap(),
        result["structuredContent"]
    );
    let outcome = &result["structuredContent"]["outcomes"][0];
    assert_eq!(outcome["id"], cache_id);
    assert_eq!(outcome["status"], "partial");
    assert!(outcome["skipped"].as_u64().unwrap() > 0);
    assert!(outcome["processedBytes"].is_u64());
    assert!(outcome["reason"].is_string());
    assert!(outcome["logError"].is_null());
    assert!(!build_cache.join("shallow").exists());
    assert_eq!(fs::read(deep.join("keep")).unwrap(), b"unreachable cache");

    drop(client.input);
    assert!(client.child.wait().unwrap().success());
    assert!(client.output.fill_buf().unwrap().is_empty());
}
