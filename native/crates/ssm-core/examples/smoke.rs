//! 실제 홈 데이터로 읽기만 하는 스모크 확인: `cargo run -p ssm-core --example smoke --release`
//! (쓰기·삭제·HTTP·config 폴더 생성 없음)

use ssm_core::{find_claude, Paths, UsageAggregator};
use std::time::Instant;

fn main() {
    let p = Paths::detect().expect("home");
    let accounts = p.load_accounts();
    println!(
        "계정 {}개: {:?}",
        accounts.len(),
        accounts.iter().map(|a| &a.name).collect::<Vec<_>>()
    );
    println!("claude: {:?}", find_claude());

    let t = Instant::now();
    let sessions = p.scan_all_sessions().unwrap();
    println!("세션 {}개 ({:?})", sessions.len(), t.elapsed());
    for s in sessions.iter().take(3) {
        let title: String = s.first_prompt.chars().take(40).collect();
        println!(
            "  {} [{}] {} | {}",
            s.modified, s.account_name, s.project_folder, title
        );
    }
    let no_prompt = sessions
        .iter()
        .filter(|s| s.first_prompt.is_empty())
        .count();
    println!("  첫 프롬프트 없음: {}", no_prompt);

    let t = Instant::now();
    let projects = p.get_projects().unwrap();
    println!("프로젝트 {}개 ({:?})", projects.len(), t.elapsed());

    let active = sessions.first().map(|s| s.session_id.clone());
    let mut agg = UsageAggregator::new();
    let t = Instant::now();
    let r1 = agg.aggregate(&p, active.as_deref());
    println!(
        "사용량 1회차 ({:?}, 파일 {}개)",
        t.elapsed(),
        agg.cached_files()
    );
    let t = Instant::now();
    let r2 = agg.aggregate(&p, active.as_deref());
    println!("사용량 2회차 (캐시, {:?})", t.elapsed());
    println!("  오늘   {:?} total={}", r2.today, r2.today.total());
    println!(
        "  7일    msgs={} total={}",
        r2.week.messages,
        r2.week.total()
    );
    println!(
        "  전체   msgs={} total={}",
        r2.all_time.messages,
        r2.all_time.total()
    );
    println!(
        "  모델별(7일): {:?}",
        r2.by_model_week
            .iter()
            .map(|(k, v)| (k, v.total()))
            .collect::<Vec<_>>()
    );
    println!("  활성 세션: {:?}", r2.active_session);
    let fresh = p.aggregate_usage(active.as_deref());
    println!(
        "  캐시 결과 == 새로 읽은 결과: {}",
        r2 == fresh && r1.all_time == fresh.all_time
    );

    if let Some(sid) = &active {
        println!(
            "세션 사용량 일치: {}",
            p.get_session_usage(sid) == r2.active_session
        );
    }
    let day_ago = chrono::Utc::now().timestamp_millis() - 86_400_000;
    println!(
        "최근 24h 새 세션: {:?}",
        p.find_new_session_since(day_ago, None)
    );
    if let Some(s) = sessions.first() {
        println!(
            "  같은 프로젝트({})로 좁힘: {:?}",
            s.project_path,
            p.find_new_session_since(day_ago, Some(&s.project_path))
        );
    }
    let (single, multi) = p.restore_oauth_caches();
    println!(
        "OAuth 캐시: 기본={} 계정별={}개",
        single.is_some(),
        multi.len()
    );
}
