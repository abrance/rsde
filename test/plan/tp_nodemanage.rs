/// 纳管节点（Node Onboarding）集成测试用例
///
/// 测试 apiserver 的 /api/nm/v1/nodes/* REST API 的完整生命周期：
///   创建 → 查询 → 列表 → 更新 → 安装 Agent → 查询安装任务 → 删除
///
/// 前置条件：
///   - 部署好的 rsde-apiserver 实例
///   - 环境变量 NM_TEST_BASE_URL（默认 http://127.0.0.1:3000）
///
/// 运行方式：
///   cargo test -p apiserver --test tp_nodemanage -- --ignored --nocapture
///
use serde::{Deserialize, Serialize};
use serde_json::Value;

// ---------------------------------------------------------------------------
// 公共辅助函数
// ---------------------------------------------------------------------------

fn base_url() -> String {
    std::env::var("NM_TEST_BASE_URL").unwrap_or_else(|_| "http://127.0.0.1:3000".to_string())
}

fn v1(path: &str) -> String {
    format!("{}/api/nm/v1{}", base_url(), path)
}

/// 生成 Legacy API 完整 URL（用于 V1 未覆盖的 PUT/DELETE 路由）
fn legacy(path: &str) -> String {
    format!("{}/api/nodes{}", base_url(), path)
}

fn unique_name(prefix: &str) -> String {
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    format!("{}-{}", prefix, ts)
}

/// 构造一个只含必填字段的创建请求 json body：name + endpoint
fn minimal_node_body(name: &str) -> Value {
    serde_json::json!({
        "name": name,
        "endpoint": format!("http://{}:8080", name),
        "labels": [],
    })
}

/// 构造一个带 ssh_link 的创建请求 json body
fn node_with_ssh_body(name: &str, ssh_link: &str, password: &str) -> Value {
    serde_json::json!({
        "name": name,
        "endpoint": format!("http://{}:8080", name),
        "labels": ["edge"],
        "ssh_link": ssh_link,
        "ssh_password": password,
    })
}

/// 构造一个完整的安装请求 json body
fn install_request_body(ssh_link: &str, password: &str, labels: &[&str]) -> Value {
    serde_json::json!({
        "ssh_link": ssh_link,
        "password": password,
        "rsagent_package_url": "https://example.com/rsagent.tar.gz",
        "install_root": "/opt/rsagent",
        "register_callback_url": "http://127.0.0.1:3000/api/nm/v1/agents/sync",
        "plugins": [],
        "labels": labels,
    })
}

/// 发送 HTTP 请求并解析 json 响应体
async fn do_post(url: &str, body: &Value) -> reqwest::Response {
    reqwest::Client::new()
        .post(url)
        .json(body)
        .send()
        .await
        .expect("POST request failed")
}

async fn do_get(url: &str) -> reqwest::Response {
    reqwest::Client::new()
        .get(url)
        .send()
        .await
        .expect("GET request failed")
}

async fn do_put(url: &str, body: &Value) -> reqwest::Response {
    reqwest::Client::new()
        .put(url)
        .json(body)
        .send()
        .await
        .expect("PUT request failed")
}

async fn do_delete(url: &str) -> reqwest::Response {
    reqwest::Client::new()
        .delete(url)
        .send()
        .await
        .expect("DELETE request failed")
}

/// 从响应中提取 data 字段
async fn extract_data(resp: reqwest::Response) -> Value {
    let json: Value = resp.json().await.expect("response is not valid JSON");
    assert_eq!(json["success"], true, "API returned success=false: {json}");
    json["data"].clone()
}

fn node_id(data: &Value) -> String {
    data["id"].as_str().expect("data.id is missing").to_string()
}

// ---------------------------------------------------------------------------
// 辅助类型
// ---------------------------------------------------------------------------

#[allow(dead_code)]
#[derive(Debug, Deserialize, Serialize)]
struct ApiResponse<T> {
    success: bool,
    data: Option<T>,
    error: Option<Value>,
}

// ===========================================================================
// 测试用例
// ===========================================================================

// ---------------------------------------------------------------------------
// 1. 健康检查
// ---------------------------------------------------------------------------

/// 健康检查接口应当返回 200
#[tokio::test]
#[ignore]
async fn test_health() {
    let url = format!("{}/health", base_url());
    let resp = do_get(&url).await;
    assert_eq!(resp.status(), 200, "/health 应当返回 200");
    println!("✓ /health → 200 OK");
}

// ---------------------------------------------------------------------------
// 2. 创建节点
// ---------------------------------------------------------------------------

/// 创建一个仅含必填字段的节点，应返回完整 Node 对象
#[tokio::test]
#[ignore]
async fn test_create_minimal_node() {
    let name = unique_name("tp-minimal");
    let body = minimal_node_body(&name);
    let resp = do_post(&v1("/nodes"), &body).await;
    assert_eq!(resp.status(), 200, "创建节点应当返回 200");

    let data = extract_data(resp).await;
    assert_eq!(data["name"], name, "节点名称不匹配");
    assert_eq!(data["status"], "offline", "新节点应当为 offline");
    assert!(data["id"].as_str().unwrap().len() > 0, "id 不应为空");
    println!("✓ 创建最小节点: id={}", data["id"]);
    println!("  name={}, endpoint={}", data["name"], data["endpoint"]);
    println!("  ssh_link={:?}", data["ssh_link"]);
}

/// 创建带 ssh_link 的节点，验证 ssh_link 被正确存储
#[tokio::test]
#[ignore]
async fn test_create_node_with_ssh_link() {
    let name = unique_name("tp-ssh");
    let body = node_with_ssh_body(&name, "root@10.0.0.8:22", "test-pass");
    let resp = do_post(&v1("/nodes"), &body).await;
    assert_eq!(resp.status(), 200);

    let data = extract_data(resp).await;
    assert_eq!(data["ssh_link"], "root@10.0.0.8:22", "ssh_link 不匹配");
    assert_eq!(data["ssh_password"], "test-pass", "ssh_password 不匹配");
    println!("✓ 创建带 ssh_link 的节点:");
    println!("  id={}, ssh_link={}", data["id"], data["ssh_link"]);
}

/// 创建带非标准端口的 ssh_link（root@10.0.0.9:2222）
#[tokio::test]
#[ignore]
async fn test_create_node_with_non_default_ssh_port() {
    let name = unique_name("tp-ssh-port");
    let body = node_with_ssh_body(&name, "admin@10.0.0.9:2222", "secret");
    let resp = do_post(&v1("/nodes"), &body).await;
    assert_eq!(resp.status(), 200);

    let data = extract_data(resp).await;
    assert_eq!(data["ssh_link"], "admin@10.0.0.9:2222");
    println!(
        "✓ 创建带非标准 ssh_port 的节点: ssh_link={}",
        data["ssh_link"]
    );
}

// ---------------------------------------------------------------------------
// 3. 查询节点
// ---------------------------------------------------------------------------

/// 查询单个节点详情，验证返回完整字段
#[tokio::test]
#[ignore]
async fn test_get_node() {
    // 先创建一个节点
    let name = unique_name("tp-get");
    let body = node_with_ssh_body(&name, "root@10.0.0.8:22", "test-pass");
    let created = extract_data(do_post(&v1("/nodes"), &body).await).await;
    let id = node_id(&created);

    // 查询详情
    let resp = do_get(&v1(&format!("/nodes/{}", id))).await;
    assert_eq!(resp.status(), 200);
    let json: Value = resp.json().await.unwrap();
    assert_eq!(json["success"], true);

    let node = &json["data"]["node"];
    assert_eq!(node["node_id"], id);
    assert_eq!(node["node_name"], name);
    assert_eq!(node["endpoint"], format!("http://{}:8080", name));
    println!("✓ 查询节点详情: node_id={}", id);
    println!(
        "  node_name={}, endpoint={}",
        node["node_name"], node["endpoint"]
    );
}

/// 查询不存在的节点应该返回 404
#[tokio::test]
#[ignore]
async fn test_get_missing_node() {
    let resp = do_get(&v1("/nodes/non-existent-id")).await;
    assert_eq!(resp.status(), 404, "不存在的节点应当返回 404");
    let json: Value = resp.json().await.unwrap();
    assert_eq!(json["success"], false);
    println!("✓ 不存在的节点返回 404: error={:?}", json["error"]);
}

// ---------------------------------------------------------------------------
// 4. 列表节点
// ---------------------------------------------------------------------------

/// 列表接口应返回 paginated 结果
#[tokio::test]
#[ignore]
async fn test_list_nodes() {
    let resp = do_get(&v1("/nodes?page=1&page_size=10")).await;
    assert_eq!(resp.status(), 200);

    let json: Value = resp.json().await.unwrap();
    assert_eq!(json["success"], true);
    let items = &json["data"]["items"];
    assert!(items.is_array(), "data.items 应为数组");
    println!(
        "✓ 列表节点: total={}, page_size={}",
        json["data"]["total"], json["data"]["page_size"]
    );
    if let Some(first) = items.as_array().and_then(|a| a.first()) {
        println!("  首个节点: node_id={}", first["node_id"]);
    }
}

// ---------------------------------------------------------------------------
// 5. 更新节点
// ---------------------------------------------------------------------------

/// 更新节点名称（使用 Legacy API PUT /node/:id，因为 V1 暂无 PUT 路由）
#[tokio::test]
#[ignore]
async fn test_update_node_name() {
    let name = unique_name("tp-upd");
    let created = extract_data(do_post(&v1("/nodes"), &minimal_node_body(&name)).await).await;
    let id = node_id(&created);

    let new_name = format!("{}-renamed", name);
    let resp = do_put(
        &legacy(&format!("/node/{}", id)),
        &serde_json::json!({"name": new_name}),
    )
    .await;
    assert_eq!(resp.status(), 200);
    let json: Value = resp.json().await.unwrap();
    assert_eq!(json["success"], true);
    assert_eq!(json["data"]["name"], new_name);
    println!("✓ 更新节点名称: {} → {}", name, new_name);
}

/// 更新节点的 ssh_link（使用 Legacy API PUT /node/:id）
#[tokio::test]
#[ignore]
async fn test_update_node_ssh_link() {
    let name = unique_name("tp-upd-ssh");
    let body = node_with_ssh_body(&name, "root@10.0.0.8:22", "old-pass");
    let created = extract_data(do_post(&v1("/nodes"), &body).await).await;
    let id = node_id(&created);
    assert_eq!(created["ssh_link"], "root@10.0.0.8:22");

    // 更新 ssh_link
    let resp = do_put(
        &legacy(&format!("/node/{}", id)),
        &serde_json::json!({"ssh_link": "admin@192.168.1.100:2222", "ssh_password": "new-pass"}),
    )
    .await;
    assert_eq!(resp.status(), 200);
    let json: Value = resp.json().await.unwrap();
    assert_eq!(json["success"], true);
    assert_eq!(json["data"]["ssh_link"], "admin@192.168.1.100:2222");
    assert_eq!(json["data"]["ssh_password"], "new-pass");
    println!("✓ 更新 ssh_link: root@10.0.0.8:22 → admin@192.168.1.100:2222");
}

// ---------------------------------------------------------------------------
// 6. 重复创建
// ---------------------------------------------------------------------------

/// 重复的 endpoint 应当返回 409 Conflict
#[tokio::test]
#[ignore]
async fn test_create_duplicate_endpoint() {
    let name = unique_name("tp-dup");
    let body = minimal_node_body(&name);
    let resp = do_post(&v1("/nodes"), &body).await;
    assert_eq!(resp.status(), 200);

    // 用同样的 endpoint 再创建一次
    let resp = do_post(&v1("/nodes"), &body).await;
    assert_eq!(resp.status(), 409, "重复 endpoint 应当返回 409");
    let json: Value = resp.json().await.unwrap();
    assert_eq!(json["success"], false);
    println!("✓ 重复 endpoint 返回 409: error={:?}", json["error"]);
}

// ---------------------------------------------------------------------------
// 7. 安装 Agent
// ---------------------------------------------------------------------------

/// 提交安装任务（带 ssh_link），验证任务被接受且 request_summary 含 ssh_link
#[tokio::test]
#[ignore]
async fn test_install_agent_with_ssh_link() {
    // 创建节点
    let name = unique_name("tp-install");
    let body = node_with_ssh_body(&name, "root@10.0.0.8:22", "test-pass");
    let created = extract_data(do_post(&v1("/nodes"), &body).await).await;
    let id = node_id(&created);

    // 提交安装任务（显式传入 ssh_link）
    let install_body = install_request_body("root@10.0.0.8:22", "test-pass", &["edge"]);
    let resp = do_post(&v1(&format!("/nodes/{}/install", id)), &install_body).await;
    assert_eq!(resp.status(), 202, "V1 安装任务应返回 202 Accepted");

    let receipt = extract_data(resp).await;
    let task_id = receipt["install_task_id"].as_str().unwrap().to_string();
    assert_eq!(receipt["accepted"], true);
    println!("✓ 提交安装任务: task_id={}", task_id);

    // 查询最新安装任务，验证 request_summary 中的 ssh_link
    let latest_resp = do_get(&v1(&format!("/nodes/{}/install-tasks:latest", id))).await;
    // 如果 404（任务已快速完成），尝试直接按 task_id 查询
    let latest = if latest_resp.status() == 404 {
        do_get(&v1(&format!("/install-tasks/{}", task_id))).await
    } else {
        latest_resp
    };
    assert_eq!(latest.status(), 200);

    let latest_json: Value = latest.json().await.unwrap();
    assert_eq!(latest_json["success"], true);
    let summary = &latest_json["data"]["request_summary"];
    assert!(!summary.is_null(), "request_summary 不应为 null");
    assert_eq!(
        summary["ssh_link"], "root@10.0.0.8:22",
        "request_summary.ssh_link 不匹配"
    );
    assert_eq!(
        summary["rsagent_package_url"], "https://example.com/rsagent.tar.gz",
        "request_summary.rsagent_package_url 不匹配"
    );
    assert_eq!(summary["labels"], serde_json::json!(["edge"]));
    println!(
        "✓ 安装任务 request_summary.ssh_link={:?}",
        summary["ssh_link"]
    );
}

/// 提交安装任务时不传 ssh_link，验证 resolve 逻辑会回退到 node.ssh_link
#[tokio::test]
#[ignore]
async fn test_install_agent_without_ssh_link_falls_back_to_node() {
    // 创建节点时存入 ssh_link
    let name = unique_name("tp-fallback");
    let body = node_with_ssh_body(&name, "admin@10.0.0.8:2222", "node-pass");
    let created = extract_data(do_post(&v1("/nodes"), &body).await).await;
    let id = node_id(&created);

    // 安装请求中不传 ssh_link，期望回退到 node.ssh_link
    let install_body = serde_json::json!({
        "password": "node-pass",
        "rsagent_package_url": "https://example.com/rsagent.tar.gz",
        "install_root": "/opt/rsagent",
        "register_callback_url": "http://127.0.0.1:3000/api/nm/v1/agents/sync",
        "plugins": [],
        "labels": ["edge"],
    });
    let resp = do_post(&v1(&format!("/nodes/{}/install", id)), &install_body).await;
    assert_eq!(
        resp.status(),
        202,
        "无 ssh_link 的安装请求应被接受（回退到节点）"
    );

    let receipt = extract_data(resp).await;
    let task_id = receipt["install_task_id"].as_str().unwrap().to_string();

    // 验证 request_summary 中的 ssh_link 来自节点
    let task_resp = do_get(&v1(&format!("/install-tasks/{}", task_id))).await;
    assert_eq!(task_resp.status(), 200);
    let task_json: Value = task_resp.json().await.unwrap();
    let summary = &task_json["data"]["request_summary"];
    assert_eq!(
        summary["ssh_link"], "admin@10.0.0.8:2222",
        "应回退到节点上的 ssh_link"
    );
    println!("✓ ssh_link 回退到节点字段: {}", summary["ssh_link"]);
}

/// 空 auth（无 password / private_key）的安装请求应被拒绝
///
/// 注意：节点必须不存有 ssh_password，否则 resolve 会回退到节点凭据导致请求成功。
#[tokio::test]
#[ignore]
async fn test_install_agent_rejects_missing_auth() {
    let name = unique_name("tp-noauth");
    // 用 minimal_node_body 创建节点 —— 不存 ssh_password，确保无凭据可回退
    let created = extract_data(do_post(&v1("/nodes"), &minimal_node_body(&name)).await).await;
    let id = node_id(&created);

    let install_body = serde_json::json!({
        "ssh_link": "root@10.0.0.8:22",
        // 故意不传 password 和 private_key
        "rsagent_package_url": "https://example.com/rsagent.tar.gz",
        "install_root": "/opt/rsagent",
        "register_callback_url": "http://127.0.0.1:3000/api/nm/v1/agents/sync",
        "plugins": [],
        "labels": [],
    });
    let resp = do_post(&v1(&format!("/nodes/{}/install", id)), &install_body).await;
    assert_eq!(resp.status(), 400, "缺少 auth 信息应返回 400");
    let json: Value = resp.json().await.unwrap();
    assert_eq!(json["success"], false);
    println!("✓ 缺少 auth 被拒绝: error={:?}", json["error"]);
}

// ---------------------------------------------------------------------------
// 8. 按 ID 查询安装任务
// ---------------------------------------------------------------------------

/// 通过 install_task_id 查询单个任务
#[tokio::test]
#[ignore]
async fn test_get_install_task_by_id() {
    let name = unique_name("tp-taskid");
    let body = node_with_ssh_body(&name, "root@10.0.0.8:22", "pwd");
    let created = extract_data(do_post(&v1("/nodes"), &body).await).await;
    let id = node_id(&created);

    let install_body = install_request_body("root@10.0.0.8:22", "pwd", &[]);
    let receipt =
        extract_data(do_post(&v1(&format!("/nodes/{}/install", id)), &install_body).await).await;
    let task_id = receipt["install_task_id"].as_str().unwrap();

    let resp = do_get(&v1(&format!("/install-tasks/{}", task_id))).await;
    assert_eq!(resp.status(), 200);
    let json: Value = resp.json().await.unwrap();
    assert_eq!(json["success"], true);
    assert_eq!(json["data"]["install_task_id"], task_id);
    assert_eq!(json["data"]["node_id"], id);
    println!("✓ 按 task_id 查询安装任务: task_id={}", task_id);
    println!("  task_state={}", json["data"]["task_state"]);
}

// ---------------------------------------------------------------------------
// 9. 删除节点
// ---------------------------------------------------------------------------

/// 删除已存在的节点（使用 Legacy API DELETE /node/:id）
#[tokio::test]
#[ignore]
async fn test_delete_node() {
    let name = unique_name("tp-del");
    let created = extract_data(do_post(&v1("/nodes"), &minimal_node_body(&name)).await).await;
    let id = node_id(&created);

    let resp = do_delete(&legacy(&format!("/node/{}", id))).await;
    assert_eq!(resp.status(), 200);
    let json: Value = resp.json().await.unwrap();
    assert_eq!(json["success"], true);
    println!("✓ 删除节点: id={}", id);

    // 确认已删除（V1 GET 应返回 404）
    let get_resp = do_get(&v1(&format!("/nodes/{}", id))).await;
    assert_eq!(get_resp.status(), 404);
    println!("✓ 确认节点已删除 → 404");
}

/// 删除不存在的节点应返回 404（使用 Legacy API DELETE /node/:id）
#[tokio::test]
#[ignore]
async fn test_delete_missing_node() {
    let resp = do_delete(&legacy("/node/non-existent-delete-id")).await;
    assert_eq!(resp.status(), 404, "删除不存在的节点应返回 404");
    println!("✓ 删除不存在的节点 → 404");
}

// ---------------------------------------------------------------------------
// 10. 状态刷新（集成）
// ---------------------------------------------------------------------------

/// 批量查询节点状态
#[tokio::test]
#[ignore]
async fn test_batch_status() {
    let name = unique_name("tp-batch");
    let created = extract_data(do_post(&v1("/nodes"), &minimal_node_body(&name)).await).await;
    let id = node_id(&created);

    let resp = do_get(&v1(&format!("/nodes/status:batch?node_ids={}", id))).await;
    assert_eq!(resp.status(), 200);
    let json: Value = resp.json().await.unwrap();
    assert_eq!(json["success"], true);
    let items = &json["data"];
    assert!(items.is_array(), "data 应为数组");
    assert_eq!(items[0]["node_id"], id);
    println!(
        "✓ 批量状态查询: node_id={}, online={:?}",
        items[0]["node_id"], items[0]["online_status"]
    );
}

// ---------------------------------------------------------------------------
// 11. Node Binding 查询
// ---------------------------------------------------------------------------

/// 查询节点绑定的 Agent（未绑定时 V1 返回 404 + success=false）
#[tokio::test]
#[ignore]
async fn test_get_binding() {
    let name = unique_name("tp-binding");
    let created = extract_data(do_post(&v1("/nodes"), &minimal_node_body(&name)).await).await;
    let id = node_id(&created);

    let resp = do_get(&v1(&format!("/nodes/{}/binding", id))).await;
    assert_eq!(resp.status(), 404, "未绑定 Agent 时应当返回 404");
    let json: Value = resp.json().await.unwrap();
    assert_eq!(json["success"], false);
    assert_eq!(json["error"]["code"], "BINDING_NOT_FOUND");
    println!(
        "✓ 查询 binding (unbound): status=404, code={:?}",
        json["error"]["code"]
    );
}

// ---------------------------------------------------------------------------
// 12. 完整纳管生命周期（端到端冒烟）
// ---------------------------------------------------------------------------

/// 模拟完整纳管流程：创建 → 查询 → 安装（带 ssh_link） → 查询安装任务 → 删除
#[tokio::test]
#[ignore]
async fn test_full_onboarding_lifecycle() {
    println!("\n========== 完整纳管生命周期测试 ==========");

    // 12.1 创建节点（含 ssh_link）
    let name = unique_name("tp-lifecycle");
    let ssh_link = "ops@192.168.1.1:2222";
    let body = node_with_ssh_body(&name, ssh_link, "lifecycle-pass");
    let created = extract_data(do_post(&v1("/nodes"), &body).await).await;
    let id = node_id(&created);
    assert_eq!(created["ssh_link"], ssh_link);
    println!("[1/5] 创建节点: id={}, ssh_link={}", id, ssh_link);

    // 12.2 查询详情
    let detail = do_get(&v1(&format!("/nodes/{}", id))).await;
    assert_eq!(detail.status(), 200);
    let detail_json: Value = detail.json().await.unwrap();
    assert_eq!(detail_json["data"]["node"]["node_id"], id);
    println!("[2/5] 查询节点详情: OK");

    // 12.3 提交安装任务
    let install_body = install_request_body(ssh_link, "lifecycle-pass", &["lifecycle"]);
    let receipt_resp = do_post(&v1(&format!("/nodes/{}/install", id)), &install_body).await;
    assert_eq!(receipt_resp.status(), 202);
    let receipt = extract_data(receipt_resp).await;
    let task_id = receipt["install_task_id"].as_str().unwrap().to_string();
    println!("[3/5] 提交安装任务: task_id={}", task_id);

    // 12.4 查询安装任务（验证 ssh_link 传递）
    let task_resp = do_get(&v1(&format!("/install-tasks/{}", task_id))).await;
    assert_eq!(task_resp.status(), 200);
    let task_json: Value = task_resp.json().await.unwrap();
    assert_eq!(task_json["data"]["request_summary"]["ssh_link"], ssh_link);
    assert_eq!(
        task_json["data"]["request_summary"]["labels"],
        serde_json::json!(["lifecycle"])
    );
    println!("[4/5] 安装任务 request_summary.ssh_link={}", ssh_link);

    // 12.5 删除节点（Legacy API）
    let del_resp = do_delete(&legacy(&format!("/node/{}", id))).await;
    assert_eq!(del_resp.status(), 200);
    let del_json: Value = del_resp.json().await.unwrap();
    assert_eq!(del_json["success"], true);
    println!("[5/5] 删除节点: OK");

    println!("========== 生命周期测试通过 ==========\n");
}
