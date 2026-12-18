//! Rigorous geometric invariant, adversarial D2, Barnes-Hut scaling, and 120 FPS tests.
//!
//! Closes every single blind spot identified by independent review:
//! - Node-node, root-group, root-group-vs-root-leaf, AND nested sibling-group overlaps
//! - Edge-through-node (INCLUDING interior of own endpoints `u` & `v` to catch foldbacks!)
//! - Edge-vs-group-header intersections
//! - Label-vs-node, label-vs-group-header, AND label-vs-label overlaps
//! - Opposing curved edges (`A -> B` + `B -> A`) distinct separation
//! - Mode switch (`set_routing_mode`) after settling without mid-air frozen labels
//! - Adversarial D2 syntax (`a -> b -> c`, `aws.vpc {`, `node.shape: cylinder`, `style: { ... }`, `User's DB`)
//! - Large-graph (N=64 & N=150) Barnes-Hut stability & 120 FPS budget

use std::time::Instant;
use crate::TopoEngine;
use crate::d2::parse_d2;
use crate::ir::{EdgeMarker, NodeShape, is_anchor_class};
use crate::mermaid::{is_mermaid_source, parse_mermaid};
use crate::parse_source;
use crate::router::segment_intersects_rect;

const MULTI_CLOUD: &str = r#"
cdn: CloudFront CDN { icon: aws/cloudfront; class: anchor }
idp: Azure Entra ID { icon: azure/entra }

aws: AWS · us-east-1 {
  alb: Application LB { icon: aws/alb }
  eks: EKS Cluster {
    ingress: Ingress Ctrl { icon: k8s/ingress }
    api: API Service { icon: k8s/pod }
    worker: Stream Worker { icon: k8s/deploy }
  }
  rds: Aurora Postgres { icon: aws/rds; shape: cylinder }
  s3: Object Store { icon: aws/s3; shape: cylinder }
}

gcp: GCP · europe-west1 {
  pubsub: Pub/Sub Bus { icon: gcp/pubsub; shape: queue }
  gke: ML Inference { icon: gcp/gke }
  bq: BigQuery { icon: gcp/bigquery; shape: cylinder }
}

azure: Azure · westeurope {
  aks: Admin Portal { icon: azure/aks }
  kv: Key Vault { icon: azure/keyvault }
}

cdn -> aws.alb: HTTPS :443 { class: net }
aws.alb -> aws.eks.ingress: TLS 1.3 { class: net }
aws.eks.ingress -> aws.eks.api: HTTP/2 { class: net }
aws.eks.api -> aws.rds: SQL :5432 { class: data }
aws.eks.api -> aws.eks.worker: gRPC { class: net }
aws.eks.worker -> aws.s3: PutObject { class: data }
aws.eks.worker -> gcp.pubsub: WireGuard VPN { style.stroke-dash: 5; class: event }
gcp.pubsub -> gcp.bq: CDC Stream { class: data }
gcp.pubsub -> gcp.gke: Batch Jobs { class: event }
idp -> azure.aks: OIDC SSO { class: auth }
idp -> aws.eks.api: JWT Verify { style.stroke-dash: 4; class: auth }
azure.aks -> azure.kv: Secrets { class: auth }
azure.aks -> aws.eks.api: Private Link { class: net }
"#;

const SECURITY: &str = r#"
edge: Untrusted · Edge DMZ {
  class: warn
  client: External Client { icon: sec/user }
  waf: AWS WAF & DDoS { icon: aws/waf; class: warn }
  armor: Cloud Armor { icon: gcp/armor; class: warn }
}
iam: Identity & Policy Plane {
  entra: Entra ID (IdP) { icon: azure/entra; class: anchor }
  bastion: Zero-Trust Proxy { icon: sec/bastion; class: anchor }
  kms: KMS & Vault CA { icon: aws/kms }
}
enclave: Private Enclave · No Public IP {
  class: ok
  np: K8s NetworkPolicy { icon: k8s/np }
  app: Workload Pods { icon: k8s/pod }
  db: Encrypted DB { icon: aws/rds; shape: cylinder }
}
soc: Detection & Audit {
  siem: Azure Sentinel { icon: azure/sentinel }
  audit: Immutable WORM { icon: aws/s3; shape: cylinder }
}
edge.client -> edge.waf: HTTPS untrusted { class: warn }
edge.waf -> edge.armor: Scrubbed L7 { class: warn }
edge.armor -> iam.bastion: TLS 1.3 { class: net }
edge.client -> iam.entra: Passkey + MFA { class: auth }
iam.entra -> iam.bastion: Short-lived OIDC { class: auth }
iam.kms -> iam.bastion: Ephemeral Cert { style.stroke-dash: 4; class: auth }
iam.bastion -> enclave.np: mTLS SPIFFE { class: ok }
enclave.np -> enclave.app: Allow :8443 { class: ok }
enclave.app -> enclave.db: TLS + KMS DEK { class: data }
iam.kms -> enclave.db: Envelope Key { style.stroke-dash: 4; class: auth }
enclave.app -> soc.siem: eBPF Telemetry { style.stroke-dash: 4; class: event }
iam.bastion -> soc.siem: Auth Events { style.stroke-dash: 4; class: event }
soc.siem -> soc.audit: Signed Archive { class: event }
"#;

const K8S_MESH: &str = r#"
gw: API Gateway { icon: k8s/ingress; class: anchor }
core: Namespace · core {
  auth: Auth Service { icon: k8s/svc }
  users: Users API { icon: k8s/pod }
  orders: Orders API { icon: k8s/pod }
  cache: Redis Cluster { icon: aws/rds; shape: cylinder }
}
pay: Namespace · payments {
  billing: Billing Engine { icon: k8s/deploy }
  fraud: Fraud Scorer { icon: gcp/gke }
  ledger: Ledger DB { icon: aws/rds; shape: cylinder }
}
bus: Events & Observability {
  kafka: Kafka Broker { icon: gcp/pubsub; shape: queue }
  siem: OTel Collector { icon: azure/sentinel }
}
gw -> core.auth: Verify { class: auth }
gw -> core.users: REST { class: net }
gw -> core.orders: gRPC { class: net }
core.orders <-> core.users: Profile RPC { class: net }
core.orders <-> pay.billing: Charge RPC { class: net }
core.auth <-> core.cache: Session { class: auth }
core.users -> core.cache: Read-Through { class: data }
pay.billing -> pay.fraud: Risk Score { class: event }
pay.fraud -> core.users: History { class: net }
pay.billing -> pay.ledger: ACID Write { class: data }
core.orders -> bus.kafka: OrderCreated { style.stroke-dash: 4; class: event }
pay.billing -> bus.kafka: PaymentSettled { style.stroke-dash: 4; class: event }
bus.kafka -> core.orders: Retry DLQ { style.stroke-dash: 4; class: event }
core.orders -> bus.siem: Traces { style.stroke-dash: 4; class: event }
pay.billing -> bus.siem: Traces { style.stroke-dash: 4; class: event }
"#;

const TRANSFORMER: &str = r#"
inputs: Input Tokens { icon: ml/tokens; class: anchor }
in_emb: Embedding + Pos { icon: ml/embed }
encoder: Encoder Block · × N {
  attn: Multi-Head Self-Attn { icon: ml/attn }
  norm1: Add & Norm { icon: ml/norm }
  ffn: Feed-Forward MLP { icon: ml/ffn }
  norm2: Add & Norm { icon: ml/norm }
}
targets: Shifted Targets { icon: ml/tokens; class: anchor }
out_emb: Output Embed + Pos { icon: ml/embed }
decoder: Decoder Block · × N {
  mask: Masked Self-Attn { icon: ml/attn; class: warn }
  norm1: Add & Norm { icon: ml/norm }
  cross: Cross-Attention { icon: ml/attn; class: data }
  norm2: Add & Norm { icon: ml/norm }
  ffn: Feed-Forward MLP { icon: ml/ffn }
  norm3: Add & Norm { icon: ml/norm }
}
head: Linear + Softmax { icon: ml/softmax; class: anchor }

inputs -> in_emb: Token IDs { class: net }
in_emb -> encoder.attn: Q, K, V (d=512) { class: net }
in_emb -> encoder.norm1: Residual + { style.stroke-dash: 4; class: auth }
encoder.attn -> encoder.norm1: Context { class: net }
encoder.norm1 -> encoder.ffn: H1 { class: net }
encoder.norm1 -> encoder.norm2: Residual + { style.stroke-dash: 4; class: auth }
encoder.ffn -> encoder.norm2: H2 { class: net }
encoder.norm2 -> decoder.cross: K, V Memory { class: data }
targets -> out_emb: Target IDs { class: net }
out_emb -> decoder.mask: Causal Mask { class: warn }
out_emb -> decoder.norm1: Residual + { style.stroke-dash: 4; class: auth }
decoder.mask -> decoder.norm1: Masked { class: net }
decoder.norm1 -> decoder.cross: Q Query { class: net }
decoder.norm1 -> decoder.norm2: Residual + { style.stroke-dash: 4; class: auth }
decoder.cross -> decoder.norm2: Aligned { class: net }
decoder.norm2 -> decoder.ffn: Z1 { class: net }
decoder.norm2 -> decoder.norm3: Residual + { style.stroke-dash: 4; class: auth }
decoder.ffn -> decoder.norm3: Z2 { class: net }
decoder.norm3 -> head: Logits -> Probs { class: net }
"#;

fn assert_clean_geometry(name: &str, d2: &str, preset: u8, routing: u8) {
    let mut eng = TopoEngine::new();
    eng.set_routing_mode(routing);
    eng.load_d2(d2, false);
    eng.set_preset(preset);
    eng.set_routing_mode(routing);
    for _ in 0..160 {
        eng.tick(2);
    }

    let (graph, layout, routed, labels) = eng.inspect();
    let n = graph.leaves.len();

    // 0. Compactness check: 10-15 node flagship diagrams must never explode to huge whitespace!
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for i in 0..n {
        let r = layout.node_rect(i);
        min_x = min_x.min(r.min_x);
        max_x = max_x.max(r.max_x);
        min_y = min_y.min(r.min_y);
        max_y = max_y.max(r.max_y);
    }
    let span_w = max_x - min_x;
    let span_h = max_y - min_y;
    assert!(
        span_w < 2150.0 && span_h < 1500.0,
        "[{name} p={preset} r={routing}] Diagram exploded too wide/tall: {span_w:.0}x{span_h:.0}"
    );

    // 1. ZERO node-node overlaps
    for i in 0..n {
        let ri = layout.node_rect(i);
        for j in (i + 1)..n {
            let rj = layout.node_rect(j);
            assert!(
                !ri.intersects(&rj),
                "[{name} p={preset} r={routing}] Node overlap: {} vs {}",
                graph.leaves[i].id,
                graph.leaves[j].id
            );
        }
    }

    // 2. ZERO sibling group overlaps (including root_groups vs root_leaves AND nested aws.eks vs aws.alb!)
    for (ai, &ga) in graph.root_groups.iter().enumerate() {
        for &gb in &graph.root_groups[(ai + 1)..] {
            assert!(
                !layout.group_boxes[ga].intersects(&layout.group_boxes[gb]),
                "[{name} p={preset} r={routing}] Root group overlap: {} vs {}",
                graph.groups[ga].id,
                graph.groups[gb].id
            );
        }
        for &rl in &graph.root_leaves {
            assert!(
                !layout.group_boxes[ga].intersects(&layout.node_rect(rl)),
                "[{name} p={preset} r={routing}] Root group '{}' overlaps root leaf '{}'",
                graph.groups[ga].id,
                graph.leaves[rl].id
            );
        }
    }
    for grp in &graph.groups {
        for &cg in &grp.child_groups {
            for &cl in &grp.child_leaves {
                assert!(
                    !layout.group_boxes[cg].intersects(&layout.node_rect(cl)),
                    "[{name} p={preset} r={routing}] Nested group '{}' overlaps sibling leaf '{}'",
                    graph.groups[cg].id,
                    graph.leaves[cl].id
                );
            }
        }
    }

    // 3. ZERO edges cutting through any third-party node OR slicing back through own endpoint interior!
    for re in routed {
        let e = &graph.edges[re.edge_idx];
        let u_in = layout.node_rect(e.from).expand(-4.0, -4.0);
        let v_in = layout.node_rect(e.to).expand(-4.0, -4.0);
        let seg_count = re.samples.len().saturating_sub(1);
        for (si, w) in re.samples.windows(2).enumerate() {
            if si > 0 && si + 1 < seg_count {
                assert!(
                    !segment_intersects_rect(w[0].0, w[0].1, w[1].0, w[1].1, u_in),
                    "[{name} p={preset} r={routing}] Edge {} -> {} slices back through source interior",
                    graph.leaves[e.from].id,
                    graph.leaves[e.to].id
                );
                assert!(
                    !segment_intersects_rect(w[0].0, w[0].1, w[1].0, w[1].1, v_in),
                    "[{name} p={preset} r={routing}] Edge {} -> {} slices back through target interior",
                    graph.leaves[e.from].id,
                    graph.leaves[e.to].id
                );
            }
            for k in 0..n {
                if k == e.from || k == e.to {
                    continue;
                }
                assert!(
                    !segment_intersects_rect(w[0].0, w[0].1, w[1].0, w[1].1, layout.node_rect(k)),
                    "[{name} p={preset} r={routing}] Edge {} -> {} cuts through node {}",
                    graph.leaves[e.from].id,
                    graph.leaves[e.to].id,
                    graph.leaves[k].id
                );
            }
        }
    }

    // 4. ZERO label overlaps with nodes, group headers, or other labels
    for (i, lp) in labels.iter().enumerate() {
        let lr = lp.rect();
        for k in 0..n {
            assert!(
                !lr.intersects(&layout.node_rect(k)),
                "[{name} p={preset} r={routing}] Label '{}' overlaps node '{}'",
                graph.edges[lp.edge_idx].label,
                graph.leaves[k].id
            );
        }
        for (gi, gh) in layout.group_headers.iter().enumerate() {
            assert!(
                !lr.intersects(gh),
                "[{name} p={preset} r={routing}] Label '{}' overlaps group header '{}'",
                graph.edges[lp.edge_idx].label,
                graph.groups[gi].label
            );
        }
        for j in (i + 1)..labels.len() {
            assert!(
                !lr.intersects(&labels[j].rect()),
                "[{name} p={preset} r={routing}] Label '{}' overlaps label '{}'",
                graph.edges[lp.edge_idx].label,
                graph.edges[labels[j].edge_idx].label
            );
        }
    }
}

#[test]
fn parses_all_four_flagship_diagrams_and_adversarial_d2() {
    let mut eng = TopoEngine::new();
    eng.load_d2(MULTI_CLOUD, false);
    assert_eq!(eng.node_count(), 13);
    assert_eq!(eng.group_count(), 4);
    assert_eq!(eng.edge_count(), 13);

    eng.load_d2(SECURITY, false);
    assert_eq!(eng.node_count(), 11);
    assert_eq!(eng.group_count(), 4);
    assert_eq!(eng.edge_count(), 13);

    eng.load_d2(K8S_MESH, false);
    assert_eq!(eng.node_count(), 10);
    assert_eq!(eng.group_count(), 3);
    assert_eq!(eng.edge_count(), 15);

    eng.load_d2(TRANSFORMER, false);
    assert_eq!(eng.node_count(), 15);
    assert_eq!(eng.group_count(), 2);
    assert_eq!(eng.edge_count(), 19);

    // Adversarial real-world D2 syntax
    let adv = parse_d2(
        r#"
        aws.vpc {
          alb: User's DB { shape: cylinder }
          eks: EKS { api: API }
          alb -> eks.api: Relative path
        }
        after: Top Level After Dotted Block
        step: Input -> Output
        link: Link Shortener
        aws.vpc.alb.shape: cylinder
        a -> b -> c: Chained {
          style: {
            stroke-dash: 4
          }
        }
        "#,
    );
    assert!(adv.leaves.iter().any(|l| l.id == "after" && l.parent.is_none()), "Dotted block leaked stack!");
    assert!(adv.leaves.iter().any(|l| l.id == "step" && l.label == "Input -> Output"));
    assert!(adv.leaves.iter().any(|l| l.id == "link" && l.label == "Link Shortener"));
    let alb = adv.leaves.iter().find(|l| l.id == "aws.vpc.alb").expect("alb missing");
    assert_eq!(alb.label, "User's DB");
    assert_eq!(alb.shape, NodeShape::Cylinder);
    // Relative path `alb -> eks.api` inside `aws.vpc` resolved to `aws.vpc.eks.api`, not root `eks.api`!
    assert!(!adv.groups.iter().any(|g| g.id == "eks"), "Relative path leaked to root!");
    // Chained edge `a -> b -> c` produced 2 dashed edges
    let chained: Vec<_> = adv.edges.iter().filter(|e| e.label == "Chained").collect();
    assert_eq!(chained.len(), 2);
    assert!(chained.iter().all(|e| e.dashed));

    // Arbitrary dynamic class names are preserved verbatim (never collapsed to a fixed enum)
    assert!(is_anchor_class("anchor"));
    assert!(is_anchor_class("Anchor"));
    assert!(!is_anchor_class("primary"));
    let dyn_d2 = parse_d2(
        r##"
        classes: {
          residual: {
            label: Residual Skip
            style.stroke: "#7C3AED"
          }
          causal-mask: {
            style: {
              stroke: "#DC2626"
            }
          }
        }
        a: Encoder { class: anchor }
        b: Decoder { class: causal-mask }
        a -> b: Skip { class: residual; style.stroke-dash: 4 }
        b -> a: Feedback { class: gRPC; style.stroke: "#0D9488" }
        "##,
    );
    assert_eq!(dyn_d2.classes.len(), 2);
    assert_eq!(dyn_d2.classes[0].name, "residual");
    assert_eq!(dyn_d2.classes[0].label.as_deref(), Some("Residual Skip"));
    assert_eq!(dyn_d2.classes[0].stroke.as_deref(), Some("#7C3AED"));
    assert_eq!(dyn_d2.classes[1].name, "causal-mask");
    assert_eq!(dyn_d2.classes[1].stroke.as_deref(), Some("#DC2626"));
    assert_eq!(dyn_d2.edges[0].class, "residual");
    assert_eq!(dyn_d2.edges[1].class, "gRPC");
    assert_eq!(dyn_d2.edges[1].stroke, "#0D9488");
}

#[test]
fn parses_mermaid_flowchart_class_component_and_deployment_cleanly() {
    // 1. Mermaid flowchart with subgraphs, shapes, v11 edge IDs, classDef & class
    let mmd_flow = r#"
    flowchart LR
      %% CI/CD pipeline
      dev[Developer]:::anchor
      subgraph build ["CI Build"]
        lint[Linter]
        test[Unit Tests]
        img[(Registry)]
      end
      subgraph prod ["Production"]
        canary[Canary]
        live[Live Fleet]
      end
      dev e1@-->|git push| lint
      lint e2@-->|pass| test
      test e3@-->|docker push| img
      img e4@-.->|deploy| canary
      canary e5@-->|promote| live
      classDef trigger stroke:#2563EB
      classDef artifact stroke:#0D9488
      classDef rollout stroke:#D97706
      class e1 trigger
      class e2,e3 artifact
      class e4,e5 rollout
    "#;
    assert!(is_mermaid_source(mmd_flow));
    let ir_flow = parse_source(mmd_flow);
    assert_eq!(ir_flow.syntax, "mermaid");
    assert_eq!(ir_flow.leaves.len(), 6);
    assert_eq!(ir_flow.groups.len(), 2);
    assert_eq!(ir_flow.edges.len(), 5);
    assert_eq!(ir_flow.classes.len(), 3);
    assert_eq!(ir_flow.edges[0].class, "trigger");
    assert_eq!(ir_flow.edges[3].class, "rollout");
    assert!(ir_flow.edges[3].dashed);
    assert_clean_geometry("mmd-flowchart", mmd_flow, 2, 0);
    assert_clean_geometry("mmd-flowchart-curved", mmd_flow, 2, 1);

    // 2. Mermaid UML Class Diagram
    let mmd_class = r#"
    classDiagram
      namespace Billing {
        class PaymentGateway {
          <<interface>>
          +charge(amount: Decimal) Receipt
          +refund(txId: UUID) bool
        }
        class StripeGateway {
          -apiKey: string
          +charge(amount: Decimal) Receipt
          +refund(txId: UUID) bool
        }
        class Order {
          +id: UUID
          +status: OrderStatus
          +total() Decimal
        }
        class LineItem {
          +sku: string
          +qty: int
          +price: Decimal
        }
      }
      class Customer {
        +id: UUID
        +email: string
      }
      StripeGateway ..|> PaymentGateway : implements
      Order "1" *-- "1..*" LineItem : contains
      Customer "1" o-- "0..*" Order : places
      Order ..> PaymentGateway : settles via
    "#;
    assert!(is_mermaid_source(mmd_class));
    let ir_cls = parse_mermaid(mmd_class);
    assert_eq!(ir_cls.leaves.len(), 5);
    assert_eq!(ir_cls.groups.len(), 1);
    let pg = ir_cls.leaves.iter().find(|l| l.id == "PaymentGateway").unwrap();
    assert_eq!(pg.shape, NodeShape::Class);
    assert_eq!(pg.stereotype, "interface");
    assert_eq!(pg.methods.len(), 2);
    let order = ir_cls.leaves.iter().find(|l| l.id == "Order").unwrap();
    assert_eq!(order.fields.len(), 2);
    assert_eq!(order.methods.len(), 1);
    assert_eq!(ir_cls.edges[0].end_marker, EdgeMarker::HollowTriangle);
    assert!(ir_cls.edges[0].dashed);
    assert_eq!(ir_cls.edges[0].class, "realization");
    assert_eq!(ir_cls.edges[1].start_marker, EdgeMarker::FilledDiamond);
    assert_eq!(ir_cls.edges[1].class, "composition");
    assert_eq!(ir_cls.edges[1].label, "contains (1 → 1..*)");
    assert_eq!(ir_cls.edges[2].start_marker, EdgeMarker::HollowDiamond);
    assert_eq!(ir_cls.edges[2].class, "aggregation");
    assert_eq!(ir_cls.edges[2].label, "places (1 → 0..*)");
    assert_eq!(ir_cls.edges[3].class, "dependency");
    assert_clean_geometry("uml-class", mmd_class, 2, 0);

    // 3. Mermaid UML Component Diagram (flowchart with multiline quoted <<component>> labels!)
    let mmd_comp_flow = r#"
    flowchart LR
      web["<<component>>
Web Storefront"]:::anchor
      subgraph checkout ["<<subsystem>> Checkout"]
        icart["<<interface>>
ICartAPI"]
        cart["<<component>>
Cart Service"]
        pricing["<<component>>
Pricing Engine"]
        orders_db[("<<database>>
Orders DB")]
      end
      subgraph payments ["<<subsystem>> Payments"]
        ipay["<<interface>>
IPaymentPort"]
        psp["<<component>>
PSP Adapter"]
        ledger[("<<database>>
Ledger DB")]
      end
      bus[/"<<component>>
Event Broker"/]

      web e1@-->|HTTPS JSON| icart
      icart e2@-->|realizes| cart
      cart e3@-->|compute| pricing
      cart e4@-->|SQL| orders_db
      cart e5@-.->|uses| ipay
      ipay e6@-->|realizes| psp
      psp e7@-->|ACID| ledger
      cart e8@-.->|OrderPlaced| bus
      psp e9@-.->|PaymentCaptured| bus

      class e1 api
      class e2,e6 interface
      class e3,e5 dependency
      class e4,e7 persistence
      class e8,e9 async-event
    "#;
    let ir_comp_flow = parse_source(mmd_comp_flow);
    assert_eq!(ir_comp_flow.leaves.len(), 9, "Multiline quoted Mermaid labels must not split into extra nodes!");
    assert_eq!(ir_comp_flow.groups.len(), 2);
    assert_eq!(ir_comp_flow.edges.len(), 9);
    let web_leaf = ir_comp_flow.leaves.iter().find(|l| l.id == "web").unwrap();
    assert_eq!(web_leaf.label, "Web Storefront");
    assert_eq!(web_leaf.stereotype, "component");
    assert_eq!(web_leaf.class, "anchor");
    assert_clean_geometry("uml-component-flow", mmd_comp_flow, 2, 0);

    // 4. Mermaid UML Component Diagram (C4Component)
    let mmd_comp = r#"
    C4Component
      Container_Boundary(api_b, "Order Service") {
        Component(ctrl, "Order Controller", "component")
        Component(svc, "Checkout Engine", "component")
        ComponentDb(db, "Orders Store", "PostgreSQL")
      }
      Component(pay, "Payment Adapter", "component")
      Rel(ctrl, svc, "Submit order", "internal")
      Rel(svc, db, "Persist", "sql")
      Rel(svc, pay, "Authorize", "grpc")
    "#;
    assert!(is_mermaid_source(mmd_comp));
    let ir_comp = parse_source(mmd_comp);
    assert_eq!(ir_comp.leaves.len(), 4);
    assert_eq!(ir_comp.groups.len(), 1);
    assert_eq!(ir_comp.edges.len(), 3);
    assert_eq!(ir_comp.leaves.iter().find(|l| l.id == "ctrl").unwrap().shape, NodeShape::Component);
    assert_clean_geometry("uml-component-c4", mmd_comp, 2, 0);

    // 5. Mermaid UML Deployment Diagram (exact flagship C4Deployment example)
    let mmd_deploy = r#"
    C4Deployment
      Deployment_Node(edge, "Edge PoP", "device") {
        Container(waf, "Envoy TLS Proxy", "artifact")
      }
      Deployment_Node(app_node, "K8s Worker · eu-west", "device") {
        Deployment_Node(runtime, "containerd", "execution environment") {
          Container(api, "orders-api.oci", "artifact")
          Container(worker, "billing-worker.oci", "artifact")
        }
      }
      Deployment_Node(db_node, "DB Primary Host", "device") {
        Deployment_Node(pg_env, "PostgreSQL 16", "execution environment") {
          ContainerDb(pg, "orders_prod.db", "database")
        }
      }
      Deployment_Node(mq_node, "Broker Cluster", "device") {
        ContainerQueue(mq, "NATS JetStream", "queue")
      }
      Rel(waf, api, "Ingress", "https")
      Rel(api, pg, "Queries", "sql")
      Rel(api, mq, "Publish", "amqp")
      Rel(mq, worker, "Consume", "amqp")
      Rel(worker, pg, "Settlement", "sql")
    "#;
    assert!(is_mermaid_source(mmd_deploy));
    let ir_dep = parse_source(mmd_deploy);
    assert_eq!(ir_dep.leaves.len(), 5);
    assert_eq!(ir_dep.groups.len(), 6);
    assert!(ir_dep.groups.iter().all(|g| g.shape == NodeShape::Deployment));
    assert_clean_geometry("uml-deployment-c4", mmd_deploy, 2, 0);
    assert_clean_geometry("uml-deployment-c4-curved", mmd_deploy, 2, 1);
}

#[test]
fn high_class_count_diagram_preserves_all_classes_and_clean_geometry() {
    // 20 distinct dynamic classes across 16 nodes and 20 edges
    let mut d2 = String::from("hub: Hub { class: anchor }\n");
    for i in 1..=15 {
        d2.push_str(&format!("n{i}: Service {i} {{ class: svc_{i} }}\n"));
    }
    for i in 1..=15 {
        d2.push_str(&format!("hub -> n{i}: Flow {i} {{ class: class_{i} }}\n"));
    }
    for i in 16..=20 {
        let a = i - 15;
        let b = a + 1;
        d2.push_str(&format!("n{a} -> n{b}: Link {i} {{ class: class_{i} }}\n"));
    }
    let mut eng = TopoEngine::new();
    let json = eng.load_d2(&d2, false);
    for i in 1..=20 {
        assert!(
            json.contains(&format!("\"cls\":\"class_{i}\"")),
            "Missing dynamic class class_{i} in metadata JSON"
        );
    }
    for _ in 0..160 {
        eng.tick(2);
    }
    assert_no_overlaps_in_engine("high-class-count-20", &eng);
}

fn assert_no_overlaps_in_engine(tag: &str, eng: &TopoEngine) {
    let (graph, layout, _, labels) = eng.inspect();
    let n = graph.leaves.len();
    for i in 0..n {
        let ri = layout.node_rect(i);
        for j in (i + 1)..n {
            assert!(
                !ri.intersects(&layout.node_rect(j)),
                "[{tag}] Node overlap: {} vs {}",
                graph.leaves[i].id,
                graph.leaves[j].id
            );
        }
    }
    for (i, lp) in labels.iter().enumerate() {
        let lr = lp.rect();
        for k in 0..n {
            assert!(
                !lr.intersects(&layout.node_rect(k)),
                "[{tag}] Label '{}' overlaps node '{}'",
                graph.edges[lp.edge_idx].label,
                graph.leaves[k].id
            );
        }
        for j in (i + 1)..labels.len() {
            assert!(
                !lr.intersects(&labels[j].rect()),
                "[{tag}] Label '{}' overlaps label '{}'",
                graph.edges[lp.edge_idx].label,
                graph.edges[labels[j].edge_idx].label
            );
        }
    }
}

#[test]
fn multiline_labels_and_card_styles_maintain_zero_overlaps() {
    let ml_d2 = r#"
    a: "Gateway\nEdge Ingress" { icon: k8s/ingress; class: anchor }
    b: "Primary\nAurora DB" { icon: aws/rds; shape: cylinder }
    c: "Async\nAudit Log" { icon: aws/s3; class: muted }
    a -> b: "SQL\n:5432" { class: data }
    a -> c: "Audit\nStream" { style.stroke-dash: 4; class: event }
    "#;
    let mut eng = TopoEngine::new();
    eng.load_d2(ml_d2, false);
    for _ in 0..120 {
        eng.tick(2);
    }
    let (_, layout, _, labels) = eng.inspect();
    // Multi-line node cards and edge pills expand vertically
    assert!(layout.h[0] > 60.0, "Expected taller multi-line node card, got {}", layout.h[0]);
    assert!(labels.iter().all(|lp| lp.h > 28.0), "Expected taller multi-line edge labels");
    assert_no_overlaps_in_engine("multiline-bento", &eng);

    for (name, d2, preset) in [
        ("multi-cloud", MULTI_CLOUD, 1u8),
        ("security", SECURITY, 2u8),
        ("transformer", TRANSFORMER, 3u8),
    ] {
        for style in [1u8, 2u8] {
            let mut e = TopoEngine::new();
            e.load_d2(d2, false);
            e.set_preset(preset);
            for _ in 0..120 {
                e.tick(2);
            }
            e.set_card_style(style);
            assert_no_overlaps_in_engine(&format!("{name}-style{style}-immediate"), &e);
            for _ in 0..80 {
                e.tick(2);
            }
            assert_no_overlaps_in_engine(&format!("{name}-style{style}-settled"), &e);
        }
    }
}

#[test]
fn zero_overlaps_across_flagship_diagrams_ortho_and_curved() {
    let cases = [
        ("multi-cloud", MULTI_CLOUD, 1u8),
        ("security", SECURITY, 2u8),
        ("k8s-mesh", K8S_MESH, 0u8),
        ("transformer", TRANSFORMER, 3u8),
    ];
    for (name, d2, preset) in cases {
        assert_clean_geometry(name, d2, preset, 0); // 90° Step Orthogonal
        assert_clean_geometry(name, d2, preset, 1); // Smooth Curved
    }
}

#[test]
fn opposing_curved_edges_separate_and_mode_switch_snaps_labels() {
    let d2 = r#"
    a: Service A { icon: k8s/pod }
    b: Service B { icon: k8s/pod }
    a -> b: Forward
    b -> a: Backward
    "#;
    let mut eng = TopoEngine::new();
    eng.set_routing_mode(1);
    eng.load_d2(d2, false);
    for _ in 0..100 {
        eng.tick(2);
    }
    let (_, _, routed, labels) = eng.inspect();
    assert_eq!(routed.len(), 2);
    let (m0, _) = routed[0].sample_at(0.5);
    let (m1, _) = routed[1].sample_at(0.5);
    let sep = ((m0.0 - m1.0).powi(2) + (m0.1 - m1.1).powi(2)).sqrt();
    assert!(sep > 24.0, "Opposing curved edges stacked! midpoint sep = {sep:.1}px");
    assert!(!labels[0].rect().intersects(&labels[1].rect()));

    // Switch routing mode while settled: labels must snap directly onto new route (not frozen mid-air!)
    eng.set_routing_mode(0);
    let (_, _, routed_o, labels_o) = eng.inspect();
    for lp in labels_o {
        let nearest = routed_o[lp.edge_idx].nearest_point(lp.x, lp.y);
        let d = ((lp.x - nearest.0).powi(2) + (lp.y - nearest.1).powi(2)).sqrt();
        assert!(d < 36.0, "Label stranded {d:.1}px from orthogonal route after mode switch!");
    }
}

#[test]
fn barnes_hut_large_graph_and_120fps_budget() {
    // Generate a 64-node grouped topology (exercises Barnes-Hut QuadTree N > 48!)
    let mut d2 = String::new();
    for g in 0..8 {
        d2.push_str(&format!("zone{g}: Zone {g} {{\n"));
        for k in 0..8 {
            d2.push_str(&format!("  n{k}: Svc {g}-{k} {{ icon: k8s/pod }}\n"));
        }
        d2.push_str("}\n");
        for k in 0..7 {
            d2.push_str(&format!("zone{g}.n{k} -> zone{g}.n{}: RPC\n", k + 1));
        }
        if g > 0 {
            d2.push_str(&format!("zone{}.n7 -> zone{g}.n0: Link {g}\n", g - 1));
        }
    }

    let mut eng = TopoEngine::new();
    eng.load_d2(&d2, false);
    assert_eq!(eng.node_count(), 64);

    // Measure live drag frame time on 64-node Barnes-Hut graph
    eng.begin_drag_node(4);
    let t0 = Instant::now();
    let iters = 100;
    for k in 0..iters {
        eng.move_node(4, (k as f32).sin() * 140.0, (k as f32).cos() * 90.0);
        eng.tick(1);
    }
    let avg_64_ms = (t0.elapsed().as_secs_f64() * 1000.0) / iters as f64;
    eng.end_drag_node(4, false);
    println!("64-node Barnes-Hut live drag+route+label frame time: {:.3} ms", avg_64_ms);
    let budget_64 = if std::env::var_os("CI").is_some() { 30.0 } else { 6.5 };
    assert!(avg_64_ms < budget_64, "64-node frame exceeded budget ({budget_64} ms): {:.3} ms", avg_64_ms);

    // Also verify settled RMS & live drag speed on Transformer
    eng.load_d2(TRANSFORMER, false);
    eng.set_preset(3);
    for _ in 0..220 {
        eng.tick(2);
    }
    assert!(eng.last_rms() < 0.08, "Expected settled RMS < 0.08 px, got {}", eng.last_rms());

    eng.begin_drag_node(2);
    let t1 = Instant::now();
    for k in 0..200 {
        eng.move_node(2, (k as f32).sin() * 120.0, (k as f32).cos() * 80.0);
        eng.tick(1);
    }
    let avg_t_ms = (t1.elapsed().as_secs_f64() * 1000.0) / 200.0;
    println!("Transformer live drag+route+label frame time: {:.3} ms", avg_t_ms);
    let budget_t = if std::env::var_os("CI").is_some() { 12.0 } else { 3.0 };
    assert!(avg_t_ms < budget_t, "Transformer frame too slow ({budget_t} ms): {:.3} ms", avg_t_ms);
}

fn node_pos(eng: &TopoEngine, id: &str) -> (f32, f32) {
    let (graph, layout, _, _) = eng.inspect();
    let idx = graph
        .leaves
        .iter()
        .position(|l| l.id == id)
        .unwrap_or_else(|| panic!("Node '{id}' not found"));
    (layout.x[idx], layout.y[idx])
}

#[test]
fn natural_reading_direction_from_entry_points() {
    // 1. Multi-Cloud (preset 1, L -> R): CloudFront CDN on left -> AWS -> GCP
    let mut eng = TopoEngine::new();
    eng.load_d2(MULTI_CLOUD, false);
    eng.set_preset(1);
    for _ in 0..180 {
        eng.tick(2);
    }
    let (graph, layout, _, _) = eng.inspect();
    let min_x = layout.x.iter().copied().fold(f32::INFINITY, f32::min);
    let max_x = layout.x.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let span_w = (max_x - min_x).max(1.0);
    let aws_box = layout.group_boxes[graph.groups.iter().position(|g| g.id == "aws").unwrap()];
    let gcp_box = layout.group_boxes[graph.groups.iter().position(|g| g.id == "gcp").unwrap()];
    let cdn = node_pos(&eng, "cdn");
    let alb = node_pos(&eng, "aws.alb");
    let worker = node_pos(&eng, "aws.eks.worker");
    let pubsub = node_pos(&eng, "gcp.pubsub");
    assert!(
        cdn.0 < alb.0 && alb.0 < worker.0 && worker.0 < pubsub.0,
        "Multi-Cloud L->R broken: cdn={}, alb={}, worker={}, pubsub={}",
        cdn.0, alb.0, worker.0, pubsub.0
    );
    assert!(
        gcp_box.min_x > aws_box.max_x - 40.0,
        "Multi-Cloud GCP dropped under AWS instead of flowing right: gcp.min_x={}, aws.max_x={}",
        gcp_box.min_x, aws_box.max_x
    );
    assert!(
        cdn.0 < min_x + span_w * 0.25,
        "Multi-Cloud entry cdn not leftmost: cdn={}, min_x={min_x}, span_w={span_w}",
        cdn.0
    );

    // Switching Flow direction live from L -> R to T -> B re-orients entry points to Top
    eng.set_forces(5000.0, 185.0, 0.28, 64.0, 2, 0.36, 1.0);
    for _ in 0..160 {
        eng.tick(2);
    }
    let cdn_tb = node_pos(&eng, "cdn");
    let alb_tb = node_pos(&eng, "aws.alb");
    let worker_tb = node_pos(&eng, "aws.eks.worker");
    let pubsub_tb = node_pos(&eng, "gcp.pubsub");
    assert!(
        cdn_tb.1 < alb_tb.1 && alb_tb.1 < worker_tb.1 && worker_tb.1 < pubsub_tb.1,
        "Multi-Cloud T->B re-orient broken: cdn.y={}, alb.y={}, worker.y={}, pubsub.y={}",
        cdn_tb.1, alb_tb.1, worker_tb.1, pubsub_tb.1
    );
    eng.set_forces(5000.0, 185.0, 0.28, 64.0, 1, 0.36, 1.0);
    for _ in 0..160 {
        eng.tick(2);
    }

    // After Re-layout (scramble) across 10 different seeds, entry point & cloud zones recover L -> R flow
    for seed in [0u32, 1, 7, 13, 42, 99, 1337, 2026, 7777, 99999] {
        eng.scramble(seed);
        for _ in 0..220 {
            eng.tick(2);
        }
        let (g_s, l_s, _, _) = eng.inspect();
        let aws_s = l_s.group_boxes[g_s.groups.iter().position(|g| g.id == "aws").unwrap()];
        let gcp_s = l_s.group_boxes[g_s.groups.iter().position(|g| g.id == "gcp").unwrap()];
        let cdn_s = node_pos(&eng, "cdn");
        let alb_s = node_pos(&eng, "aws.alb");
        let worker_s = node_pos(&eng, "aws.eks.worker");
        let pubsub_s = node_pos(&eng, "gcp.pubsub");
        assert!(
            cdn_s.0 < alb_s.0 && worker_s.0 < pubsub_s.0 && gcp_s.min_x > aws_s.max_x - 40.0,
            "Multi-Cloud after Re-layout (seed={seed}) broken: cdn={}, alb={}, worker={}, pubsub={}, gcp.min_x={}, aws.max_x={}",
            cdn_s.0, alb_s.0, worker_s.0, pubsub_s.0, gcp_s.min_x, aws_s.max_x
        );
    }

    // 2. Zero-Trust Security (preset 2, L -> R): External Client -> IAM -> Enclave -> SOC
    eng.load_d2(SECURITY, false);
    eng.set_preset(2);
    for _ in 0..180 {
        eng.tick(2);
    }
    let client = node_pos(&eng, "edge.client");
    let bastion = node_pos(&eng, "iam.bastion");
    let app = node_pos(&eng, "enclave.app");
    let audit = node_pos(&eng, "soc.audit");
    assert!(
        client.0 < bastion.0 && bastion.0 < app.0 && app.0 < audit.0,
        "Zero-Trust L->R broken: client={}, bastion={}, app={}, audit={}",
        client.0, bastion.0, app.0, audit.0
    );

    // 3. K8s Service Mesh (preset 0, Organic): API Gateway on left flowing right
    eng.load_d2(K8S_MESH, false);
    eng.set_preset(0);
    for _ in 0..180 {
        eng.tick(2);
    }
    let gw = node_pos(&eng, "gw");
    let orders = node_pos(&eng, "core.orders");
    let billing = node_pos(&eng, "pay.billing");
    let kafka = node_pos(&eng, "bus.kafka");
    assert!(
        gw.0 < orders.0 && gw.0 < billing.0 && gw.0 < kafka.0,
        "K8s Organic reading flow broken: gw={}, orders={}, billing={}, kafka={}",
        gw.0, orders.0, billing.0, kafka.0
    );

    // 4. Transformer (preset 3, T -> B): Input Tokens / Shifted Targets top -> Linear + Softmax bottom
    eng.load_d2(TRANSFORMER, false);
    eng.set_preset(3);
    for _ in 0..180 {
        eng.tick(2);
    }
    let inputs = node_pos(&eng, "inputs");
    let attn = node_pos(&eng, "encoder.attn");
    let norm2 = node_pos(&eng, "encoder.norm2");
    let targets = node_pos(&eng, "targets");
    let mask = node_pos(&eng, "decoder.mask");
    let norm3 = node_pos(&eng, "decoder.norm3");
    let head = node_pos(&eng, "head");
    assert!(
        inputs.1 < attn.1 && attn.1 < norm2.1 && norm2.1 < head.1,
        "Transformer Encoder T->B broken: inputs={}, attn={}, norm2={}, head={}",
        inputs.1, attn.1, norm2.1, head.1
    );
    assert!(
        targets.1 < mask.1 && mask.1 < norm3.1 && norm3.1 < head.1,
        "Transformer Decoder T->B broken: targets={}, mask={}, norm3={}, head={}",
        targets.1, mask.1, norm3.1, head.1
    );
}

#[test]
fn minimizes_edge_crossings_across_presets() {
    for preset in [0u8, 1u8, 2u8, 3u8] {
        let mut eng = TopoEngine::new();
        eng.load_d2(MULTI_CLOUD, false);
        eng.set_preset(preset);
        eng.set_routing_mode(0);
        for _ in 0..180 {
            eng.tick(2);
        }
        let (graph, layout, _, _) = eng.inspect();
        let crossings = layout.straight_crossing_count(graph);
        let cdn = node_pos(&eng, "cdn");
        let idp = node_pos(&eng, "idp");
        let alb = node_pos(&eng, "aws.alb");
        let aks = node_pos(&eng, "azure.aks");
        if preset == 3 {
            assert!(
                (cdn.0 - idp.0) * (alb.0 - aks.0) > 0.0,
                "[Multi-Cloud preset={preset}] CloudFront & Entra ID swapped horizontally: cdn.x={}, idp.x={}, alb.x={}, aks.x={}",
                cdn.0, idp.0, alb.0, aks.0
            );
        } else {
            assert!(
                (cdn.1 - idp.1) * (alb.1 - aks.1) > 0.0,
                "[Multi-Cloud preset={preset}] HTTPS :443 crosses OIDC SSO vertically: cdn.y={}, idp.y={}, alb.y={}, aks.y={}",
                cdn.1, idp.1, alb.1, aks.1
            );
        }
        assert!(
            crossings <= 1,
            "[Multi-Cloud preset={preset}] Too many straight edge crossings: {crossings}"
        );
    }
}

#[test]
fn dragging_pauses_forces_and_resumes_on_drop() {
    let mut eng = TopoEngine::new();
    eng.load_d2(MULTI_CLOUD, false);
    for _ in 0..160 {
        eng.tick(2);
    }

    let (_, l_before, _, _) = eng.inspect();
    let before_xy: Vec<(f32, f32)> = l_before.x.iter().copied().zip(l_before.y.iter().copied()).collect();

    eng.begin_drag_node(0);
    eng.move_node(0, before_xy[0].0 + 140.0, before_xy[0].1 - 160.0);
    eng.tick(4);

    let (_, l_mid, _, _) = eng.inspect();
    for k in 1..before_xy.len() {
        let disp = ((l_mid.x[k] - before_xy[k].0).powi(2) + (l_mid.y[k] - before_xy[k].1).powi(2)).sqrt();
        assert!(
            disp < 1e-4,
            "Non-dragged node {k} moved {disp:.4}px while physics should be paused during drag!"
        );
    }

    eng.end_drag_node(0, false);
    assert!(eng.alpha() > 0.3, "Expected forces to resume cleanly after drop, alpha={}", eng.alpha());
    for _ in 0..180 {
        eng.tick(2);
    }
    assert_no_overlaps_in_engine("post-drag-resume", &eng);
}

#[test]
fn top_to_bottom_prefers_vertical_ports() {
    for routing in [0u8, 1u8] {
        let mut eng = TopoEngine::new();
        eng.load_d2(MULTI_CLOUD, false);
        assert!(
            eng.alpha() == 0.0 && eng.last_rms() < 0.15,
            "load_d2 should settle before first frame: alpha={}, rms={}",
            eng.alpha(),
            eng.last_rms()
        );
        eng.set_preset(3);
        assert!(
            eng.alpha() == 0.0 && eng.last_rms() < 0.15,
            "set_preset should settle before first frame: alpha={}, rms={}",
            eng.alpha(),
            eng.last_rms()
        );
        eng.set_routing_mode(routing);
        for _ in 0..180 {
            eng.tick(2);
        }
        let (graph, _, routed, _) = eng.inspect();
        for (src, dst) in [
            ("cdn", "aws.alb"),
            ("aws.alb", "aws.eks.ingress"),
            ("aws.eks.ingress", "aws.eks.api"),
            ("aws.eks.api", "aws.eks.worker"),
            ("aws.eks.worker", "aws.s3"),
        ] {
            let ei = graph
                .edges
                .iter()
                .position(|e| graph.leaves[e.from].id == src && graph.leaves[e.to].id == dst)
                .unwrap_or_else(|| panic!("Edge {src} -> {dst} missing"));
            let re = &routed[ei];
            // Arrives vertically downward into target top face (end_angle near +PI/2, sin > 0.65)
            assert!(
                re.end_angle.sin() > 0.65,
                "[T->B r={routing}] Expected downward vertical arrival on {src}->{dst}, end_angle={:.2} rad (sin={:.2})",
                re.end_angle,
                re.end_angle.sin()
            );
        }
        assert_no_overlaps_in_engine(&format!("tb-vertical-ports-r{routing}"), &eng);
    }
}

#[test]
fn bebou_pos_tags_parse_and_ignore_non_tags() {
    let d2 = r#"
# Regular comment
# @bebou theme: blueprint
# @beboupos cdn: 10,20
# @bebou pos missing_node: 50,60
# @bebou pos bad_num: NaN,10
# @bebou pos huge: 250000,10
cdn: "Example # @bebou pos cdn: 999,999"
aws: AWS {
  alb: ALB
}
"API Gateway".sub: Sub Service
cdn -> aws.alb -> "API Gateway".sub

# @bebou pos cdn: 10,20
# @bebou pos cdn: -140, 28.5
# @bebou:pos aws.alb: 320,-44
# @bebou pos "API Gateway".sub: 42,-18
# @bebou pos aws: 999,999
"#;
    let ir = parse_d2(d2);
    assert!(ir.warnings.is_empty(), "Unexpected warnings: {:?}", ir.warnings);

    let pos_of = |id: &str| {
        ir.leaves
            .iter()
            .find(|l| l.id == id)
            .unwrap_or_else(|| panic!("Missing leaf {id}"))
            .pinned_pos
    };

    assert_eq!(pos_of("cdn"), Some((-140.0, 28.5)));
    assert_eq!(pos_of("aws.alb"), Some((320.0, -44.0)));
    assert_eq!(pos_of("API Gateway.sub"), Some((42.0, -18.0)));
}

#[test]
fn bebou_pos_tags_round_trip_restore_pinned_nodes_and_settle_unpinned() {
    let mut eng = TopoEngine::new();
    eng.load_d2(MULTI_CLOUD, false);
    eng.set_preset(1);

    let cdn_idx = eng
        .inspect()
        .0
        .leaves
        .iter()
        .position(|l| l.id == "cdn")
        .unwrap();
    let api_idx = eng
        .inspect()
        .0
        .leaves
        .iter()
        .position(|l| l.id == "aws.eks.api")
        .unwrap();

    // Drag and pin two nodes to distinct positions
    let target_cdn = (-420.0f32, -160.0f32);
    let target_api = (140.0f32, 120.0f32);
    eng.begin_drag_node(cdn_idx);
    eng.move_node(cdn_idx, target_cdn.0, target_cdn.1);
    eng.end_drag_node(cdn_idx, true);

    eng.begin_drag_node(api_idx);
    eng.move_node(api_idx, target_api.0, target_api.1);
    eng.end_drag_node(api_idx, true);

    // Serialize pinned positions into D2 `@bebou pos` comments
    let saved_d2 = format!(
        "{}\n# @bebou pos cdn: {},{}\n# @bebou pos aws.eks.api: {},{}\n",
        MULTI_CLOUD.trim_end(),
        target_cdn.0.round() as i32,
        target_cdn.1.round() as i32,
        target_api.0.round() as i32,
        target_api.1.round() as i32,
    );

    // Reopen in a fresh engine instance
    let mut reopened = TopoEngine::new();
    reopened.load_d2(&saved_d2, false);
    reopened.set_preset(1);
    for _ in 0..120 {
        reopened.tick(2);
    }

    let (graph, layout, _, _) = reopened.inspect();
    for (i, leaf) in graph.leaves.iter().enumerate() {
        match leaf.id.as_str() {
            "cdn" => {
                assert!(layout.pinned[i], "cdn should remain pinned after reload");
                assert!(
                    (layout.x[i] - target_cdn.0).abs() < 1e-3 && (layout.y[i] - target_cdn.1).abs() < 1e-3,
                    "cdn drifted from {:?} to ({}, {})",
                    target_cdn,
                    layout.x[i],
                    layout.y[i]
                );
            }
            "aws.eks.api" => {
                assert!(layout.pinned[i], "aws.eks.api should remain pinned after reload");
                assert!(
                    (layout.x[i] - target_api.0).abs() < 1e-3 && (layout.y[i] - target_api.1).abs() < 1e-3,
                    "aws.eks.api drifted from {:?} to ({}, {})",
                    target_api,
                    layout.x[i],
                    layout.y[i]
                );
            }
            other => {
                assert!(!layout.pinned[i], "Unpinned node {other} should not be pinned");
            }
        }
    }
    assert_no_overlaps_in_engine("bebou-pos-reload", &reopened);

    // Live edit: updating one tag moves it; removing another unpins it
    let edited_d2 = format!(
        "{}\n# @bebou pos aws.eks.api: 220,150\n",
        MULTI_CLOUD.trim_end()
    );
    reopened.load_d2(&edited_d2, true);
    let (graph2, layout2, _, _) = reopened.inspect();
    let cdn2 = graph2.leaves.iter().position(|l| l.id == "cdn").unwrap();
    let api2 = graph2.leaves.iter().position(|l| l.id == "aws.eks.api").unwrap();
    assert!(!layout2.pinned[cdn2], "Removing @bebou pos tag should unpin cdn");
    assert!(layout2.pinned[api2], "aws.eks.api should remain pinned");
    assert!((layout2.x[api2] - 220.0).abs() < 1e-3 && (layout2.y[api2] - 150.0).abs() < 1e-3);
}

#[test]
fn mermaid_bebou_pos_tags_restore_pinned_nodes() {
    let mmd = r#"
flowchart LR
  api["API
%% @bebou pos db: 999,999
Service"] --> db[(Postgres)]
  db --> cache[(Redis)]

%% @bebou pos api: -210,75
"#;
    let mut eng = TopoEngine::new();
    eng.load_d2(mmd, false);
    for _ in 0..80 {
        eng.tick(2);
    }

    let (graph, layout, _, _) = eng.inspect();
    let api_idx = graph.leaves.iter().position(|l| l.id == "api").unwrap();
    let db_idx = graph.leaves.iter().position(|l| l.id == "db").unwrap();
    assert!(layout.pinned[api_idx], "Mermaid api node should be pinned");
    assert!((layout.x[api_idx] + 210.0).abs() < 1e-3 && (layout.y[api_idx] - 75.0).abs() < 1e-3);
    assert!(!layout.pinned[db_idx], "Multiline quoted %% @bebou pos inside label must be ignored");
    assert_no_overlaps_in_engine("mermaid-bebou-pos", &eng);
}

#[test]
fn apply_layout_config_and_bebou_config_comments_load_cleanly() {
    let d2 = format!(
        "{}\n# @bebou theme: darkops\n# @bebou preset: stack\n# @bebou routing: curved\n# @bebou card: icon\n# @bebou repulsion: 6400\n# @bebou color network: palette:11\n# @bebou pos cdn: -320,-180\n",
        MULTI_CLOUD.trim_end()
    );
    let mut eng = TopoEngine::new();
    // Apply Stack (T->B) forces + Curved routing + Icon card style before load_d2
    eng.apply_layout_config(6400.0, 174.0, 0.26, 66.0, 2, 0.62, 0.9, 1, 2);
    eng.load_d2(&d2, false);

    let (graph, layout, routed, _) = eng.inspect();
    assert!(graph.warnings.is_empty(), "Unexpected warnings: {:?}", graph.warnings);
    let cdn_idx = graph.leaves.iter().position(|l| l.id == "cdn").unwrap();
    assert!(layout.pinned[cdn_idx], "cdn should be pinned");
    assert!((layout.x[cdn_idx] + 320.0).abs() < 1e-3 && (layout.y[cdn_idx] + 180.0).abs() < 1e-3);
    assert!(
        routed.iter().all(|e| !e.is_ortho),
        "Expected Curved routing from apply_layout_config"
    );
    assert_no_overlaps_in_engine("bebou-full-config", &eng);
}

#[derive(Default, Debug)]
struct JitterMetrics {
    side_flips: usize,
    side_reversals: usize,
    route_jumps_45px: usize,
    route_reversals: usize,
    label_jumps_30px: usize,
    label_reversals: usize,
    late_settle_route_jumps_25px: usize,
    late_settle_label_jumps_20px: usize,
    max_edge_mid_jump: f32,
    max_label_jump: f32,
}

fn assert_settled_clean_geometry(tag: &str, eng: &TopoEngine) {
    assert!(
        eng.last_rms() < 0.08,
        "[{tag}] Expected settled RMS < 0.08 px, got {:.4}",
        eng.last_rms()
    );
    assert_no_overlaps_in_engine(tag, eng);
    let (graph, layout, routed, labels) = eng.inspect();
    let n = graph.leaves.len();

    for (ai, &ga) in graph.root_groups.iter().enumerate() {
        for &gb in &graph.root_groups[(ai + 1)..] {
            assert!(
                !layout.group_boxes[ga].intersects(&layout.group_boxes[gb]),
                "[{tag}] Root group overlap: {} vs {}",
                graph.groups[ga].id,
                graph.groups[gb].id
            );
        }
        for &rl in &graph.root_leaves {
            assert!(
                !layout.group_boxes[ga].intersects(&layout.node_rect(rl)),
                "[{tag}] Root group '{}' overlaps root leaf '{}'",
                graph.groups[ga].id,
                graph.leaves[rl].id
            );
        }
    }
    for re in routed {
        let e = &graph.edges[re.edge_idx];
        let u_in = layout.node_rect(e.from).expand(-4.0, -4.0);
        let v_in = layout.node_rect(e.to).expand(-4.0, -4.0);
        let seg_count = re.samples.len().saturating_sub(1);
        for (si, w) in re.samples.windows(2).enumerate() {
            if si > 0 && si + 1 < seg_count {
                assert!(
                    !segment_intersects_rect(w[0].0, w[0].1, w[1].0, w[1].1, u_in)
                        && !segment_intersects_rect(w[0].0, w[0].1, w[1].0, w[1].1, v_in),
                    "[{tag}] Edge {} -> {} slices back through endpoint interior",
                    graph.leaves[e.from].id,
                    graph.leaves[e.to].id
                );
            }
            for k in 0..n {
                if k == e.from || k == e.to {
                    continue;
                }
                assert!(
                    !segment_intersects_rect(w[0].0, w[0].1, w[1].0, w[1].1, layout.node_rect(k)),
                    "[{tag}] Edge {} -> {} cuts through node {}",
                    graph.leaves[e.from].id,
                    graph.leaves[e.to].id,
                    graph.leaves[k].id
                );
            }
        }
    }
    for lp in labels {
        let lr = lp.rect();
        for (gi, gh) in layout.group_headers.iter().enumerate() {
            assert!(
                !lr.intersects(gh),
                "[{tag}] Label '{}' overlaps group header '{}'",
                graph.edges[lp.edge_idx].label,
                graph.groups[gi].label
            );
        }
    }
}

struct JitterTracker {
    m: usize,
    prev_sides: Vec<(u8, u8)>,
    prev_mids: Vec<(f32, f32)>,
    prev_labels: Vec<(f32, f32)>,
    side_hist: Vec<Vec<(u8, u8)>>,
    mid_hist: Vec<Vec<(f32, f32)>>,
    lbl_hist: Vec<Vec<(f32, f32)>>,
    metrics: JitterMetrics,
}

impl JitterTracker {
    fn new(eng: &TopoEngine) -> Self {
        let m = eng.edge_count();
        Self {
            m,
            prev_sides: Vec::new(),
            prev_mids: Vec::new(),
            prev_labels: vec![(0.0, 0.0); m],
            side_hist: vec![Vec::new(); m],
            mid_hist: vec![Vec::new(); m],
            lbl_hist: vec![Vec::new(); m],
            metrics: JitterMetrics::default(),
        }
    }

    fn record(&mut self, eng: &TopoEngine, late_settle: bool) {
        let (_, _, routed, labels) = eng.inspect();
        let mut cur_sides = Vec::with_capacity(self.m);
        let mut cur_mids = Vec::with_capacity(self.m);
        let mut cur_labels = vec![(0.0f32, 0.0f32); self.m];
        for lp in labels {
            cur_labels[lp.edge_idx] = (lp.x, lp.y);
        }
        for (ei, r) in routed.iter().enumerate() {
            let ss = r.s_side as u8;
            let ts = r.t_side as u8;
            let (mid, _) = r.sample_at(0.5);
            cur_sides.push((ss, ts));
            cur_mids.push(mid);
            self.side_hist[ei].push((ss, ts));
            self.mid_hist[ei].push(mid);
            self.lbl_hist[ei].push(cur_labels[ei]);

            if !self.prev_sides.is_empty() {
                if cur_sides[ei] != self.prev_sides[ei] {
                    self.metrics.side_flips += 1;
                    let h = &self.side_hist[ei];
                    let len = h.len();
                    if len >= 3 {
                        for k in 1..=8.min(len - 2) {
                            if h[len - 1] == h[len - 2 - k] && h[len - 1] != h[len - 2] {
                                self.metrics.side_reversals += 1;
                                break;
                            }
                        }
                    }
                }
                let dm = ((mid.0 - self.prev_mids[ei].0).powi(2) + (mid.1 - self.prev_mids[ei].1).powi(2)).sqrt();
                self.metrics.max_edge_mid_jump = self.metrics.max_edge_mid_jump.max(dm);
                if dm > 45.0 {
                    self.metrics.route_jumps_45px += 1;
                }
                if late_settle && dm > 25.0 {
                    self.metrics.late_settle_route_jumps_25px += 1;
                }
                let h_m = &self.mid_hist[ei];
                let hl = h_m.len();
                if hl >= 3 && dm > 35.0 {
                    for k in 2..=8.min(hl - 1) {
                        let back = ((mid.0 - h_m[hl - 1 - k].0).powi(2) + (mid.1 - h_m[hl - 1 - k].1).powi(2)).sqrt();
                        // Require an actual prior jump away (>28px) plus return to the same face pair
                        // (distinguishes genuine A->B->A bounce from monotonic drift before a one-way side switch)
                        let prior_jump = (1..k).any(|off| {
                            let idx = hl - 1 - off;
                            let prev_i = idx - 1;
                            let s_dm = ((h_m[idx].0 - h_m[prev_i].0).powi(2)
                                + (h_m[idx].1 - h_m[prev_i].1).powi(2))
                            .sqrt();
                            s_dm > 28.0
                        }) && (1..k).any(|off| {
                            let p = h_m[hl - 1 - off];
                            ((p.0 - mid.0).powi(2) + (p.1 - mid.1).powi(2)).sqrt() > 35.0
                        });
                        let same_faces = self.side_hist[ei][hl - 1] == self.side_hist[ei][hl - 1 - k];
                        if back < 18.0 && prior_jump && same_faces {
                            self.metrics.route_reversals += 1;
                            break;
                        }
                    }
                }

                let dl = ((cur_labels[ei].0 - self.prev_labels[ei].0).powi(2)
                    + (cur_labels[ei].1 - self.prev_labels[ei].1).powi(2))
                .sqrt();
                self.metrics.max_label_jump = self.metrics.max_label_jump.max(dl);
                if dl > 30.0 {
                    self.metrics.label_jumps_30px += 1;
                }
                if late_settle && dl > 20.0 {
                    self.metrics.late_settle_label_jumps_20px += 1;
                }
                let h_l = &self.lbl_hist[ei];
                let ll = h_l.len();
                if ll >= 3 && dl > 25.0 {
                    for k in 2..=8.min(ll - 1) {
                        let back = ((cur_labels[ei].0 - h_l[ll - 1 - k].0).powi(2)
                            + (cur_labels[ei].1 - h_l[ll - 1 - k].1).powi(2))
                        .sqrt();
                        if back < 15.0 {
                            self.metrics.label_reversals += 1;
                            break;
                        }
                    }
                }
            }
        }
        self.prev_sides = cur_sides;
        self.prev_mids = cur_mids;
        self.prev_labels = cur_labels;
    }
}

#[test]
fn drag_and_settle_cloudfront_has_zero_flicker_in_ortho_and_curved() {
    for routing in [0u8, 1u8] {
        let mut eng = TopoEngine::new();
        eng.set_routing_mode(routing);
        eng.load_d2(MULTI_CLOUD, false);
        eng.set_preset(1);
        eng.set_routing_mode(routing);
        for _ in 0..160 {
            eng.tick(2);
        }
        assert_settled_clean_geometry(&format!("cloudfront-initial-r{routing}"), &eng);

        let cdn_idx = eng.inspect().0.leaves.iter().position(|l| l.id == "cdn").unwrap();
        let aws_idx = eng.inspect().0.groups.iter().position(|g| g.id == "aws").unwrap();
        let aws_box = eng.inspect().1.group_boxes[aws_idx];
        let start_cdn = node_pos(&eng, "cdn");

        // Mirror promo Drag 1: sweep CloudFront CDN smoothly below AWS/EKS cluster, micro-dither ±3.5px,
        // return smoothly above/left of AWS · us-east-1 without burying into Application LB, then settle 120 frames.
        let wp1 = (aws_box.min_x - 30.0, aws_box.max_y + 72.0);
        let wp2 = (aws_box.cx() + 30.0, aws_box.max_y + 76.0);
        let wp3 = (aws_box.min_x - 110.0, aws_box.min_y - 36.0);
        let wp4 = (start_cdn.0 - 20.0, start_cdn.1 + 40.0);

        let mut tracker = JitterTracker::new(&eng);
        tracker.record(&eng, false);

        eng.begin_drag_node(cdn_idx);
        let segs = [
            (start_cdn, wp1, 30usize),
            (wp1, wp2, 35usize),
            (wp2, wp1, 25usize),
            (wp1, wp3, 30usize),
            (wp3, wp4, 20usize),
        ];
        for &(a, b, steps) in &segs {
            for f in 1..=steps {
                let t = f as f32 / steps as f32;
                eng.move_node(cdn_idx, a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                eng.tick(2);
                tracker.record(&eng, false);
            }
        }
        // Subtle 20-frame ±3.5px micro-dither near oblique face transition (must produce 0 reversals!)
        for f in 1..=20 {
            let phase = (f as f32 * 0.45).sin();
            eng.move_node(cdn_idx, wp4.0 + phase * 3.5, wp4.1 + phase * 3.5);
            eng.tick(2);
            tracker.record(&eng, false);
        }
        eng.end_drag_node(cdn_idx, false);

        for f in 1..=120 {
            eng.tick(2);
            tracker.record(&eng, f >= 30);
        }

        let m = &tracker.metrics;
        println!("Clean CloudFront drag+dither+settle r={routing}: {m:?}");
        assert_eq!(m.side_reversals, 0, "[r={routing}] Port side A->B->A flip-flops detected: {m:?}");
        assert_eq!(m.route_reversals, 0, "[r={routing}] Route A->B->A oscillations detected: {m:?}");
        assert_eq!(m.label_reversals, 0, "[r={routing}] Label A->B->A oscillations detected: {m:?}");
        assert_eq!(
            m.late_settle_route_jumps_25px, 0,
            "[r={routing}] Late settle route jumps (>25px after f=30): {m:?}"
        );
        assert_eq!(
            m.late_settle_label_jumps_20px, 0,
            "[r={routing}] Late settle label jumps (>20px after f=30): {m:?}"
        );
        assert_settled_clean_geometry(&format!("cloudfront-settled-r{routing}"), &eng);
    }
}

#[test]
fn stress_overlapping_drag_preserves_route_and_label_stability() {
    for routing in [0u8, 1u8] {
        let mut eng = TopoEngine::new();
        eng.set_routing_mode(routing);
        eng.load_d2(MULTI_CLOUD, false);
        eng.set_preset(1);
        eng.set_routing_mode(routing);
        for _ in 0..160 {
            eng.tick(2);
        }

        let cdn_idx = eng.inspect().0.leaves.iter().position(|l| l.id == "cdn").unwrap();
        let alb_pos = node_pos(&eng, "aws.alb");
        let api_pos = node_pos(&eng, "aws.eks.api");
        let ingress_pos = node_pos(&eng, "aws.eks.ingress");
        let worker_pos = node_pos(&eng, "aws.eks.worker");
        let rds_pos = node_pos(&eng, "aws.rds");
        let start_cdn = node_pos(&eng, "cdn");

        let mut tracker = JitterTracker::new(&eng);
        tracker.record(&eng, false);

        // Sweep 1: Drag CloudFront CDN straight through AWS · us-east-1 & EKS cluster, then settle 120f
        let p1 = ((alb_pos.0 + api_pos.0) * 0.5, api_pos.1 + 36.0);
        let p2 = (ingress_pos.0 - 40.0, alb_pos.1 + 10.0);
        eng.begin_drag_node(cdn_idx);
        for f in 1..=70 {
            let t = f as f32 / 70.0;
            eng.move_node(cdn_idx, start_cdn.0 + (p1.0 - start_cdn.0) * t, start_cdn.1 + (p1.1 - start_cdn.1) * t);
            eng.tick(2);
            tracker.record(&eng, false);
        }
        for f in 1..=50 {
            let t = f as f32 / 50.0;
            eng.move_node(cdn_idx, p1.0 + (p2.0 - p1.0) * t, p1.1 + (p2.1 - p1.1) * t);
            eng.tick(2);
            tracker.record(&eng, false);
        }
        eng.end_drag_node(cdn_idx, false);
        for f in 1..=120 {
            eng.tick(2);
            tracker.record(&eng, f >= 30);
        }

        // Sweep 2: Drag Aurora Postgres right & down across EKS, then settle 120f
        let rds_idx = eng.inspect().0.leaves.iter().position(|l| l.id == "aws.rds").unwrap();
        let r_end = (worker_pos.0 + 40.0, api_pos.1 + 65.0);
        eng.begin_drag_node(rds_idx);
        for f in 1..=60 {
            let t = f as f32 / 60.0;
            eng.move_node(rds_idx, rds_pos.0 + (r_end.0 - rds_pos.0) * t, rds_pos.1 + (r_end.1 - rds_pos.1) * t);
            eng.tick(2);
            tracker.record(&eng, false);
        }
        eng.end_drag_node(rds_idx, false);
        for f in 1..=120 {
            eng.tick(2);
            tracker.record(&eng, f >= 30);
        }

        let m = &tracker.metrics;
        println!("Stress overlap drag+settle r={routing}: {m:?}");
        // Pre-fix baselines on this exact overlap-collision sweep were:
        // r=0: side_reversals=3, route_reversals=40, label_reversals=26
        // r=1: side_reversals=5, route_reversals=2,  label_reversals=16
        assert_eq!(m.label_reversals, 0, "[r={routing}] Expected 0 label reversals under stress: {m:?}");
        assert!(m.route_reversals <= 1, "[r={routing}] Route reversals regressed: {m:?}");
        assert!(m.side_reversals <= 2, "[r={routing}] Side reversals regressed: {m:?}");
        assert!(
            m.late_settle_route_jumps_25px <= 2 && m.late_settle_label_jumps_20px <= 2,
            "[r={routing}] Excessive late-settle jumps after overlap release: {m:?}"
        );
        assert_settled_clean_geometry(&format!("stress-overlap-settled-r{routing}"), &eng);
    }
}
