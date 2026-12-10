# 프로젝트 하늘(Haneul) 메모리

이 문서는 하늘 물류·커머스 플랫폼의 운영 환경, 아키텍처 결정(ADR), 장애 회고, 팀 규칙, 고객사 계약, 제품 로드맵을 정리한 프로젝트 메모리다.

---

## 1. 사용자 및 협업 선호

### 1.1 호칭 및 보고 형식
- 사용자는 **지훈님**으로 부른다.
- 보고서를 쓸 때는 항상 **3줄 요약을 맨 위에** 둔다.
- 상세 내용은 표 대신 **글머리표(bullet)** 위주로 간결하게 정리한다.
- 보고서나 요약문에는 **이모지(emoji)를 사용하지 않는다.** (지훈님이 보고서 내 이모지 사용을 싫어한다.)
- 수치 비교 시 전주 대비 또는 목표 대비 증감률을 함께 적는다.
- 긴 로그 원문이나 SQL 전체를 그대로 붙이지 말고, 핵심 수치와 원인만 요약해서 보고한다.

### 1.2 회의 및 온콜 일정
- 팀 **주간 정기 회의**: 매주 **화요일 10:30**, 회의실 **한라**에서 진행한다. 온라인 참석자는 Google Meet 링크(meet-haneul-weekly)를 사용한다.
- 백엔드/인프라 온콜 로테이션(haneul-primary): 매주 **월요일 09시**에 교대한다.
- 온콜 핸드오프 시 지난주 알람 발생 건수와 미해결 티켓을 Jira OPS 보드에 공유한다.
- 디자인-개발 싱크: 격주 목요일 14:00, 회의실 백두에서 진행하며 신규 컴포넌트 스펙을 확정한다.
- 월간 아키텍처 리뷰: 매월 둘째 주 수요일 16:00, 회의실 금강.

### 1.3 담당자 및 정산 연락처
- **결제 모듈 오너**: **윤서진** (PG 연동, 환불, 정산 배치 담당)
- 주문/장바구니 모듈 오너: 강도현 (주문 상태 머신, 재고 차감 트랜잭션 담당)
- 물류/배송 추적 모듈 오너: 이수민 (택배사 웹훅, 송장 출력, 배송 SLA 모니터링 담당)
- 인증/권한 모듈 오너: 최민호 (Okta SSO, RBAC, API 키 발급 담당)
- 데이터/검색 모듈 오너: 정우성 (BigQuery 파이프라인, Meilisearch 색인 담당)
- **비용 정산 자료 수신자**: 매월 5영업일까지 클라우드 및 SaaS 비용 정산 자료를 재무팀 **박하은**에게 전달한다.

---

## 2. 인프라 및 운영 환경

### 2.1 데이터베이스
- **운영 DB** 접속 정보: 호스트 db-prod-02.haneul.internal, 포트 6432 (PgBouncer 경유, 읽기 전용 레플리카는 db-prod-ro.haneul.internal:6432).
- 구형 운영 DB(db-prod-01)는 2026-08에 폐기되었다.
- 스테이징 DB: db-stg-01.haneul.internal, 포트 5432.
- **운영 DB 스냅샷**: 매일 03:00 (KST)에 자동 생성하며 **35일** 동안 보관한다.
- 마이그레이션은 반드시 sqlx migrate로 작성하고, 100만 행 이상 테이블에 LOCK을 거는 DDL은 CONCURRENTLY 또는 pg_repack을 사용한다.
- 주요 스키마: orders, order_items, payments, shipments, settlement_batches, audit_logs, api_clients.

### 2.2 캐시 및 메시지 큐
- 운영 Redis 클러스터: redis-prod-01.haneul.internal:6379 (세션 및 rate limit 용도)와 redis-prod-02.haneul.internal:6379 (상품/재고 캐시).
- 캐시 키 네이밍 규칙: {env}:{service}:{entity}:{id} 형식을 사용한다. 예: prod:order:cart:u_9812.
- **메시지 큐 선정 (ADR-014)**: 기존 RabbitMQ 클러스터의 운영 복잡도와 파티션 복구 지연 문제로 인해 **NATS JetStream**을 표준 메시지 큐로 채택했다. 주문 이벤트와 배송 상태 웹훅 파이프라인은 모두 JetStream 스트림(ORDERS, SHIPMENTS)을 사용한다.

### 2.3 데이터 웨어하우스 및 로그
- **운영 지표 BigQuery 데이터셋**: haneul-dw.ops_mart에 일별 주문, 배송 SLA, 장애 복구 시간(MTTR) 지표를 적재한다.
- 원천 이벤트 로그는 haneul-dw.raw_events에 저장되며, dbt 배치가 매일 04:00 KST에 ops_mart로 집계한다.
- **서버 로그 시간대**: 모든 애플리케이션 서버 로그는 **UTC** 기준으로 남긴다. (Kibana/Grafana 조회 시 브라우저 로컬 시간으로 변환해 본다.)
- **감사 로그(Audit Log)**: 보안 규정 준수를 위해 **400일** 동안 WORM S3 버킷(haneul-audit-archive)에 보관한다.

### 2.4 네트워크, VPN 및 콘솔 접근
- **스테이징 VPN 설정**: 1Password의 Infra/staging-wg 항목에서 WireGuard 설정 파일을 받아 사용한다.
- 운영망 SSH 접근은 직접 허용하지 않으며, AWS SSM Session Manager 또는 Tailscale ACL 승인을 거친다.
- **관리자 콘솔 로그인**: **Okta SSO**와 **하드웨어 보안 키**(YubiKey 등 FIDO2 키)가 모두 필요하다. SMS OTP나 앱 TOTP만으로는 관리자 콘솔에 접근할 수 없다.
- 사내 IP 대역 외에서 스테이징 API를 호출할 때는 반드시 staging-wg VPN을 연결해야 한다.

### 2.5 클라우드 비용 및 알림 채널
- **월 클라우드 예산 상한**: **1,850만 원** (AWS + GCP 합산). 80% 도달 시 #infra-cost 슬랙 채널에 경고가 발송된다.
- **푸시 알림**: 기존 OneSignal 사용을 종료하고 **FCM 직접 연동**으로 전환했다. (모바일 클라이언트 토큰 갱신 배치도 FCM 기준으로 개편 완료.)
- 장애 알람은 PagerDuty를 통해 #ops-alerts 채널과 온콜 담당자(haneul-primary)에게 동시 전파된다.

---

## 3. 서비스 아키텍처 및 마이크로서비스 목록

### 3.1 핵심 백엔드 서비스
- gateway-api (Rust/Axum): 외부/내부 트래픽 라우팅, JWT 검증, rate limit 적용.
- order-core (Rust): 장바구니, 주문 생성, 재고 예약, 주문 상태 전이 관리.
- pay-bridge (Go): KG이니시스, 토스페이먼츠, 네이버페이 PG 연동 및 환불 처리.
- ship-tracker (Rust): 택배사 7곳(CJ, 한진, 롯데, 우체국 등) 송장 추적 및 고객사 웹훅 발송.
- notify-worker (Node.js): FCM 푸시, 카카오 알림톡, 이메일 발송 비동기 워커.
- settle-batch (Python): 일별/월별 가맹점 정산 파일 생성 및 대사.

### 3.2 정기 배치 스케줄 (KST 기준)
- 00:15: PG 일일 거래 대사 배치 (settle-batch)
- 02:00: 만료된 장바구니 및 미결제 주문 자동 취소 (order-core)
- 03:00: 운영 DB 스냅샷 생성 (AWS RDS / 35일 보관)
- 04:00: BigQuery raw_events -> ops_mart 집계 (dbt)
- 05:30: 비활성 FCM 토큰 정리 및 통계 갱신 (notify-worker)
- 매시 10분: 배송 추적 지연 건 재조회 및 SLA 경고 체크 (ship-tracker)

---

## 4. 개발·배포·보안 규칙

### 4.1 코드 리뷰 및 테스트 기준
- **PR 머지 조건**: 최소 **승인 2명**이 필요하며, 그중 **1명은 반드시 해당 모듈 오너**여야 한다.
- **신규 코드 테스트 커버리지 기준**: **라인 커버리지 80% 이상**을 충족해야 CI가 통과한다.
- 린트/포맷: Rust는 cargo clippy -- -D warnings와 cargo fmt --check, TypeScript는 eslint + prettier를 강제한다.
- DB 스키마 변경이 포함된 PR은 반드시 다운그레이드(롤백) 가능 여부와 락 영향도를 PR 설명에 적는다.

### 4.2 배포 및 동결 정책
- **배포 동결(Code/Deploy Freeze) 기간**: 매달 **마지막 금요일 18시**부터 다음 **월요일 10시**까지 운영 배포를 금지한다. (월말 정산 및 대량 주문 처리 안정성 확보 목적. 긴급 보안 패치는 CTO 승인 후 예외 적용.)
- 카나리 배포는 전체 트래픽의 5% -> 25% -> 100% 순서로 각 단계 15분 관찰 후 승격한다.
- 롤백은 ArgoCD에서 직전 리비전으로 즉시 되돌린다.
- 금요일 16시 이후에는 비긴급 배포를 가급적 지양한다.

### 4.3 기능 플래그 및 오픈소스 정책
- **기능 플래그 네이밍 규칙**: team.feature.yyyymm 형식을 따른다. (예: pay.instant_refund.202611) 출시 후 90일이 지난 플래그는 정리 대상이다.
- **금지 오픈소스 라이선스**: **AGPL** 라이선스 코드와 의존성은 사내 서비스에 포함할 수 없다. GPL 계열도 서버 배포 시 법무 검토가 필수이며, 기본 허용 라이선스는 MIT, Apache-2.0, BSD-2/3-Clause, MPL-2.0이다.
- 신규 서드파티 크레이트/패키지 추가 시 cargo-deny 또는 license-checker CI 단계가 자동 검증한다.

---

## 5. 아키텍처 결정 기록 (ADR 요약)

### ADR-005: API 버저닝 정책
- 외부 공개 API는 URL 경로(/v1/, /v2/) 기반 버저닝을 사용한다.
- 구버전 API는 신규 버전 출시 후 최소 12개월간 지원하고, 90일 전 고객사 공지 후 폐기한다.

### ADR-008: 분산 락 및 멱등성 키 저장소
- 결제 승인 및 재고 차감 멱등성 키는 TTL 24시간으로 Redis에 저장하되, 최종 무결성은 PostgreSQL UNIQUE 제약으로 보장한다.

### ADR-009: API 게이트웨이 타임아웃 표준화
- 외부 고객사 API 호출 타임아웃은 연결 3초, 전체 응답 15초를 기본으로 한다.
- 재시도는 멱등성이 보장된 GET과 Idempotency-Key가 포함된 POST에만 최대 2회(지수 백오프) 허용한다.

### ADR-011: 결제 원장 이중 기입 검증
- 결제 승인/취소 트랜잭션은 PostgreSQL 원장 테이블과 일일 PG 대사 파일 간 자정 배치를 통해 1원 단위까지 대조한다.
- 불일치 건이 1건이라도 발견되면 자동으로 정산 보류 상태로 전환하고 윤서진에게 PagerDuty 알림을 보낸다.

### ADR-012: 이미지 리사이징 파이프라인 분리
- 상품 썸네일 생성을 동기 API에서 분리해 Cloudflare Images + 백그라운드 워커로 이전했다. 평균 상세 페이지 응답 속도가 340ms에서 110ms로 개선되었다.

### ADR-013: 지도 API 전환 검토 보류
- 모바일 및 관제 웹의 지도 API를 **네이버 지도로 바꾸는 일은 요금(비용)이 올라서 보류**되었다. 현행 Kakao Map + 자체 캐시 조합을 유지하며, 분기별 트래픽 추이를 보고 재검토한다.

### ADR-014: 메시지 큐 표준으로 NATS JetStream 채택
- RabbitMQ의 미러 큐 동기화 지연과 메모리 급증 이슈 때문에 **NATS JetStream**을 신규 표준으로 채택했다. 디스크 기반 스트림 복제와 컨슈머 ACK 제어가 단순하고, Go/Rust 클라이언트 지연이 2ms 이하로 안정적이다.

### ADR-015: 검색 인덱스 분리
- 상품 검색은 PostgreSQL pg_trgm에서 Meilisearch 클러스터로 단계적 이전 중이다. 한국어 형태소 분석(nori 기반)은 2027년 1분기에 2차 적용한다.

---

## 6. 장애 회고 (Postmortem)

### INC-2210: 정산 파일 SFTP 전송 타임아웃 (2026-08-03)
- 원인: 고객사 SFTP 서버의 방화벽 정책 변경으로 패시브 모드 포트가 차단됨.
- 조치: 고객사 네트워크 팀과 화이트리스트 재등록 및 전송 실패 시 10분 간격 3회 재시도 추가.

### INC-2254: 물류 송장 출력 지연 (2026-09-14)
- 원인: 외부 택배사 API 응답 지연(평균 8초)으로 워커 스레드 풀이 고갈됨.
- 조치: 택배사별 서킷 브레이커와 전용 큐 분리 적용.

### INC-2291: 세션 및 장바구니 쓰기 실패 장애 (2026-10-22)
- **원인**: 운영 Redis 클러스터(redis-prod-01)의 **maxmemory 정책이 noeviction**으로 설정되어 있어, 메모리가 상한에 도달하자 모든 신규 SET 쓰기 요청이 실패했다.
- 영향: 약 23분간 신규 로그인 및 장바구니 담기 오류 발생.
- 재발 방지: 세션/임시 캐시 Redis의 정책을 allkeys-lru로 변경하고, 메모리 사용률 75% 경고 알람을 추가했다. (단, 분산 락 전용 Redis는 noeviction을 유지한다.)

### INC-2307: 배송 상태 알림 중복/누락 장애 (2026-11-18)
- 원인: 푸시 전환 직전 레거시 배치의 중복 실행으로 일부 고객에게 지연 알림이 누락되거나 잘못된 도착 예정 안내가 발송됨.
- **고객 보상**: **영향 고객 312명에게 5,000원 쿠폰**을 일괄 발급했다.
- 재발 방지: 배치 락 키에 실행 일자 + 배치명을 포함하고, FCM 전환 후 레거시 스케줄러를 완전 비활성화했다.

---

## 7. 제품·디자인·외부 API 스펙

### 7.1 모바일 앱 및 디자인 시스템
- **최소 지원 iOS 버전**: **iOS 16** (2026년 하반기부터 iOS 15 지원을 종료했다. Android 최소 지원은 API 26 / Android 8.0.)
- **모바일 앱 v4.2 출시일**: **2027-01-19** 예정. 주요 포함 기능은 실시간 배송 지도 개선, 간편결제 생체인증, 오프라인 바코드 조회다.
- **디자인 시스템 주 색상(primary)**: **#1F6FEB** (보조 강조색 #0D9488, 위험 #DC2626, 본문 텍스트 #111827).
- 타이포그래피 기본 폰트는 Pretendard, 고정폭 코드는 JetBrains Mono를 사용한다.
- 모바일 앱 v4.1은 2026-11-02에 출시되었으며 다크모드 대비 개선이 포함되었다.

### 7.2 외부 제공 API 정책
- **배송 추적 API rate limit**: **고객사당 분당 600 요청**으로 제한한다. 초과 시 429 Too Many Requests와 Retry-After 헤더를 반환한다.
- 주문 생성 API rate limit: 고객사당 분당 300 요청.
- 상품 조회 API rate limit: 고객사당 분당 1,200 요청.
- 웹훅 서명은 X-Haneul-Signature 헤더(HMAC-SHA256)로 검증하며, 타임스탬프 허용 오차는 5분이다.

---

## 8. 주요 고객사 계약 및 SLA

### 8.1 그린마트 (GreenMart)
- **계약 갱신일**: **2027-03-31**
- 서비스 범위: 당일 배송 추적 API, 정산 리포트 자동 연동, 전담 슬랙 채널 지원.
- SLA: 월 가용성 99.95%, 장애 1등급 초동 대응 15분 이내.

### 8.2 한빛물류 (Hanbit Logistics)
- 계약 갱신일: 2027-06-30
- 서비스 범위: 창고 입출고 스캔 API, 일일 재고 스냅샷 SFTP 전송.
- 특이사항: 매주 일요일 02:00~04:00 정기 점검 시간에는 재고 동기화를 일시 중지한다.

### 8.3 블루리테일 (BlueRetail)
- 계약 갱신일: 2026-12-31 (자동 연장 조항 포함, 60일 전 통지 없으면 1년 연장).
- 서비스 범위: 반품 회수 예약 API 및 고객 알림톡/FCM 연동.

### 8.4 다온프레시 (Daon Fresh)
- 계약 갱신일: 2027-09-15
- 서비스 범위: 냉장/냉동 콜드체인 온도 센서 웹훅 수집 및 이탈 알람.
- SLA: 센서 데이터 수집 지연 30초 이내, 월 가용성 99.9%.

---

## 9. 2026년 4분기 ~ 2027년 1분기 운영 체크리스트 및 OKR 회고

### 9.1 분기 운영 체크리스트
- 2026-12-15: 연말 물량 대비 부하 테스트 (목표 RPS 3,500, p99 < 250ms).
- 2026-12-20: 블루리테일 API 키 순환 점검.
- 2027-01-12: 모바일 앱 v4.2 스토어 심사 제출 (출시일 2027-01-19 일주일 전).
- 2027-02-01: 90일 경과 기능 플래그(team.feature.yyyymm) 일괄 정리.
- 2027-03-01: 그린마트 계약 갱신(2027-03-31) 사전 미팅 및 사용량 리포트 발송.

### 9.2 2026년 3분기 OKR 회고 요약
- KR1: 결제 API p99 지연 300ms 이하 달성 -> 245ms로 초과 달성.
- KR2: 배송 추적 웹훅 전달 성공률 99.9% -> 99.94% 달성.
- KR3: 클라우드 월 비용 10% 절감 -> RDS 인스턴스 라이트사이징 및 S3 Intelligent-Tiering 적용으로 월 180만 원 절감.
- 개선 필요 사항: 스테이징 환경 데이터 마스킹 자동화 배치 안정화 필요.

---

## 10. 외부 벤더 및 서드파티 연동 메모
- PG사: KG이니시스(주력), 토스페이먼츠(간편결제), 네이버페이(자체 연동).
- SMS/알림톡: 비즈뿌리오(주력), 카카오 알림톡 API v2 사용.
- 모니터링/관측성: Prometheus + Grafana(메트릭), Loki(로그), Sentry(프론트/모바일 에러 수집).
- CI/CD: GitHub Actions + AWS ECR + ArgoCD (ap-northeast-2 EKS 클러스터).
- 비밀 관리: AWS Secrets Manager(런타임 주입) + 1Password(개발자 공유 자격 증명).


---

## 11. 알람 임계치 및 장애 대응 런북

### 11.1 API 게이트웨이 알람 기준
- 5xx 오류율 1% 초과가 3분 이상 지속되면 Warning, 3% 초과가 2분 이상 지속되면 Critical(PagerDuty 즉시 호출).
- p95 응답 지연이 800ms를 5분 이상 넘으면 슬랙 #ops-alerts에 자동 경고 발송.
- Rate limit 429 응답이 특정 고객사에서 분당 100건 이상 10분간 발생하면 기술지원팀에 공유해 연동 버그 여부를 확인한다.

### 11.2 데이터베이스 및 커넥션 풀 런북
- PgBouncer 대기 큐(cl_waiting)가 20을 초과하면 즉시 읽기 레플리카 부하와 장기 실행 쿼리(pg_stat_activity)를 점검한다.
- CPU 사용률 85% 이상 5분 지속 시 슬로우 쿼리 로그를 확인하고, 필요 시 pg_terminate_backend는 모듈 오너 승인 후 실행한다.
- 디스크 여유 공간이 20% 미만으로 떨어지면 임시 인덱스 정리 및 WAL 보관 주기 점검을 수행한다.

### 11.3 메시지 큐(NATS JetStream) 점검 절차
- 컨슈머 lag(pending messages)이 10,000건을 넘고 감소 추세가 아니면 워커 파드 오토스케일 상태(HPA)를 확인한다.
- Dead Letter Queue(DLQ)로 빠진 메시지는 재처리 스크립트(scripts/replay_dlq.py)로 원인을 제거한 뒤 일괄 재주입한다.

---

## 12. 주요 데이터베이스 테이블 및 인덱스 설계 메모

### 12.1 주문 및 결제 핵심 테이블
- orders(id, client_id, status, total_amount, currency, created_at, updated_at): 복합 인덱스 (client_id, created_at DESC).
- order_items(id, order_id, sku_id, quantity, unit_price): 외래 키 order_id 인덱스 필수.
- payments(id, order_id, pg_provider, pg_tid, amount, status, approved_at): pg_tid 유니크 인덱스로 중복 승인 방지.
- settlement_batches(id, merchant_id, target_date, gross_amount, fee_amount, net_amount, status): 월말 대사 조회용 (merchant_id, target_date).

### 12.2 물류 및 감사 테이블
- shipments(id, order_id, carrier_code, tracking_number, status, shipped_at, delivered_at): (carrier_code, tracking_number) 인덱스.
- audit_logs(id, actor_id, action, resource_type, resource_id, ip_address, created_at): 월별 파티셔닝 적용.
- api_clients(id, name, tier, rate_limit_rpm, webhook_url, created_at): 고객사별 API 키 해시와 허용 IP 목록 관리.

---

## 13. 스테이징 및 QA 환경 운영 지침
- 스테이징 환경 배포는 main 브랜치 머지 시 GitHub Actions가 자동으로 수행한다.
- 매주 수요일 01:00에 운영 DB 익명화 덤프를 스테이징으로 복원해 테스트 데이터를 최신화한다.
- 개인정보(이름, 전화번호, 주소, 계좌번호)는 복원 파이프라인에서 결정론적 해시 또는 더미 값으로 치환한다.
- 외부 PG 테스트는 각 PG사의 샌드박스 키를 사용하며, 실제 카드 결제가 발생하지 않도록 환경 변수 PAYMENT_SANDBOX=true를 강제한다.

---

## 14. 사내 용어집 및 약어 정리
- **OMS (Order Management System)**: 주문 생성부터 취소/반품까지의 상태를 관리하는 order-core 중심 도메인.
- **WMS (Warehouse Management System)**: 물류 센터 입출고 및 재고 실사를 담당하는 연동 시스템.
- **SLA (Service Level Agreement)**: 고객사 계약에 명시된 가용성 및 장애 대응 시간 목표.
- **MTTR (Mean Time To Recovery)**: 장애 인지 후 서비스 정상화까지 걸린 평균 복구 시간.
- **PG (Payment Gateway)**: 전자결제대행사.
- **DLQ (Dead Letter Queue)**: 지정된 재시도 횟수를 초과해 처리 실패한 이벤트가 격리되는 큐.
- **WORM (Write Once Read Many)**: 감사 로그 위변조 방지를 위한 1회 쓰기/다회 읽기 스토리지 정책.

---

## 15. 2026년 상반기 주요 마일스톤 기록
- 2026-02-14: gateway-api Rust/Axum 전환 완료 (기존 Node.js 대비 메모리 사용량 65% 감소).
- 2026-04-08: 한빛물류 창고 입출고 API v2 정식 오픈.
- 2026-06-19: 감사 로그 WORM S3 아카이브 파이프라인 구축 및 보안 심사 통과.
- 2026-08-25: 구형 운영 DB(db-prod-01) 트래픽 100% 이전 완료 및 인스턴스 종료.
- 2026-10-05: 푸시 알림 OneSignal -> FCM 직접 연동 마이그레이션 완료.
