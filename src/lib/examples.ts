import type { DiagramExample } from './types';

export const EXAMPLES: DiagramExample[] = [
  {
    id: 'multi-cloud',
    label: 'Multi-Cloud Infra',
    desc: 'AWS + GCP + Azure Kubernetes (D2)',
    preset: 1,
    routing: 0,
    d2: `# Multi-cloud Kubernetes + analytics topology
cdn: CloudFront CDN {
  icon: aws/cloudfront
  class: anchor
}
idp: Azure Entra ID {
  icon: azure/entra
}

aws: AWS · us-east-1 {
  alb: Application LB {
    icon: aws/alb
  }
  eks: EKS Cluster {
    ingress: Ingress Ctrl { icon: k8s/ingress }
    api: API Service { icon: k8s/pod }
    worker: Stream Worker { icon: k8s/deploy }
  }
  rds: Aurora Postgres {
    icon: aws/rds
    shape: cylinder
  }
  s3: Object Store {
    icon: aws/s3
    shape: cylinder
  }
}

gcp: GCP · europe-west1 {
  pubsub: Pub/Sub Bus {
    icon: gcp/pubsub
    shape: queue
  }
  gke: ML Inference {
    icon: gcp/gke
  }
  bq: BigQuery {
    icon: gcp/bigquery
    shape: cylinder
  }
}

azure: Azure · westeurope {
  aks: Admin Portal { icon: azure/aks }
  kv: Key Vault { icon: azure/keyvault }
}

cdn -> aws.alb: HTTPS :443 { class: network }
aws.alb -> aws.eks.ingress: TLS 1.3 { class: network }
aws.eks.ingress -> aws.eks.api: HTTP/2 { class: network }
aws.eks.api -> aws.rds: SQL :5432 { class: data }
aws.eks.api -> aws.eks.worker: gRPC { class: network }
aws.eks.worker -> aws.s3: PutObject { class: data }
aws.eks.worker -> gcp.pubsub: WireGuard VPN { style.stroke-dash: 5; class: event }
gcp.pubsub -> gcp.bq: CDC Stream { class: data }
gcp.pubsub -> gcp.gke: Batch Jobs { class: event }
idp -> azure.aks: OIDC SSO { class: auth }
idp -> aws.eks.api: JWT Verify { style.stroke-dash: 4; class: auth }
azure.aks -> azure.kv: Secrets { class: auth }
azure.aks -> aws.eks.api: Private Link { class: network }`,
  },
  {
    id: 'security',
    label: 'Zero-Trust Security',
    desc: 'DMZ, identity plane & enclave (D2)',
    preset: 2,
    routing: 0,
    d2: `# Zero-Trust network & security boundaries
edge: Untrusted · Edge DMZ {
  class: untrusted
  client: External Client { icon: sec/user }
  waf: AWS WAF & DDoS { icon: aws/waf; class: untrusted }
  armor: Cloud Armor { icon: gcp/armor; class: untrusted }
}

iam: Identity & Policy Plane {
  entra: Entra ID (IdP) { icon: azure/entra; class: anchor }
  bastion: Zero-Trust Proxy { icon: sec/bastion; class: anchor }
  kms: KMS & Vault CA { icon: aws/kms }
}

enclave: Private Enclave · No Public IP {
  class: trusted
  np: K8s NetworkPolicy { icon: k8s/np }
  app: Workload Pods { icon: k8s/pod }
  db: Encrypted DB { icon: aws/rds; shape: cylinder }
}

soc: Detection & Audit {
  siem: Azure Sentinel { icon: azure/sentinel }
  audit: Immutable WORM { icon: aws/s3; shape: cylinder }
}

edge.client -> edge.waf: HTTPS untrusted { class: untrusted }
edge.waf -> edge.armor: Scrubbed L7 { class: untrusted }
edge.armor -> iam.bastion: TLS 1.3 { class: network }
edge.client -> iam.entra: Passkey + MFA { class: auth }
iam.entra -> iam.bastion: Short-lived OIDC { class: auth }
iam.kms -> iam.bastion: Ephemeral Cert { style.stroke-dash: 4; class: auth }
iam.bastion -> enclave.np: mTLS SPIFFE { class: trusted }
enclave.np -> enclave.app: Allow :8443 { class: trusted }
enclave.app -> enclave.db: TLS + KMS DEK { class: data }
iam.kms -> enclave.db: Envelope Key { style.stroke-dash: 4; class: auth }
enclave.app -> soc.siem: eBPF Telemetry { style.stroke-dash: 4; class: telemetry }
iam.bastion -> soc.siem: Auth Events { style.stroke-dash: 4; class: telemetry }
soc.siem -> soc.audit: Signed Archive { class: telemetry }`,
  },
  {
    id: 'k8s-mesh',
    label: 'K8s Service Mesh',
    desc: 'Cyclic microservices & events (D2)',
    preset: 0,
    routing: 1,
    d2: `# Cyclic microservice mesh (non-DAG topology)
gw: API Gateway {
  icon: k8s/ingress
  class: anchor
}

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
gw -> core.users: REST { class: rpc }
gw -> core.orders: gRPC { class: rpc }
core.orders <-> core.users: Profile RPC { class: rpc }
core.orders <-> pay.billing: Charge RPC { class: rpc }
core.auth <-> core.cache: Session { class: auth }
core.users -> core.cache: Read-Through { class: data }
pay.billing -> pay.fraud: Risk Score { class: event }
pay.fraud -> core.users: History { class: rpc }
pay.billing -> pay.ledger: ACID Write { class: data }
core.orders -> bus.kafka: OrderCreated { style.stroke-dash: 4; class: event }
pay.billing -> bus.kafka: PaymentSettled { style.stroke-dash: 4; class: event }
bus.kafka -> core.orders: Retry DLQ { style.stroke-dash: 4; class: event }
core.orders -> bus.siem: Traces { style.stroke-dash: 4; class: telemetry }
pay.billing -> bus.siem: Traces { style.stroke-dash: 4; class: telemetry }`,
  },
  {
    id: 'transformer',
    label: 'Transformer (ML)',
    desc: 'Attention, residual & mask (D2)',
    preset: 3,
    routing: 0,
    d2: `# Pedagogic diagram: Transformer (Attention Is All You Need)
inputs: Input Tokens {
  icon: ml/tokens
  class: anchor
}
in_emb: Embedding + Pos {
  icon: ml/embed
}

encoder: Encoder Block · × N {
  attn: Multi-Head Self-Attn { icon: ml/attn }
  norm1: Add & Norm { icon: ml/norm }
  ffn: Feed-Forward MLP { icon: ml/ffn }
  norm2: Add & Norm { icon: ml/norm }
}

targets: Shifted Targets {
  icon: ml/tokens
  class: anchor
}
out_emb: Output Embed + Pos {
  icon: ml/embed
}

decoder: Decoder Block · × N {
  mask: Masked Self-Attn { icon: ml/attn; class: causal-mask }
  norm1: Add & Norm { icon: ml/norm }
  cross: Cross-Attention { icon: ml/attn; class: kv-memory }
  norm2: Add & Norm { icon: ml/norm }
  ffn: Feed-Forward MLP { icon: ml/ffn }
  norm3: Add & Norm { icon: ml/norm }
}

head: Linear + Softmax {
  icon: ml/softmax
  class: anchor
}

inputs -> in_emb: Token IDs { class: tensor }
in_emb -> encoder.attn: Q, K, V (d=512) { class: tensor }
in_emb -> encoder.norm1: Residual + { style.stroke-dash: 4; class: residual }
encoder.attn -> encoder.norm1: Context { class: tensor }
encoder.norm1 -> encoder.ffn: H1 { class: tensor }
encoder.norm1 -> encoder.norm2: Residual + { style.stroke-dash: 4; class: residual }
encoder.ffn -> encoder.norm2: H2 { class: tensor }

encoder.norm2 -> decoder.cross: K, V Memory { class: kv-memory }

targets -> out_emb: Target IDs { class: tensor }
out_emb -> decoder.mask: Causal Mask { class: causal-mask }
out_emb -> decoder.norm1: Residual + { style.stroke-dash: 4; class: residual }
decoder.mask -> decoder.norm1: Masked { class: tensor }
decoder.norm1 -> decoder.cross: Q Query { class: tensor }
decoder.norm1 -> decoder.norm2: Residual + { style.stroke-dash: 4; class: residual }
decoder.cross -> decoder.norm2: Aligned { class: tensor }
decoder.norm2 -> decoder.ffn: Z1 { class: tensor }
decoder.norm2 -> decoder.norm3: Residual + { style.stroke-dash: 4; class: residual }
decoder.ffn -> decoder.norm3: Z2 { class: tensor }
decoder.norm3 -> head: Logits -> Probs { class: tensor }`,
  },
  {
    id: 'mermaid-pipeline',
    label: 'CI/CD Pipeline',
    desc: 'Mermaid flowchart + classDef',
    preset: 2,
    routing: 0,
    d2: `flowchart LR
  %% Native Mermaid flowchart with subgraphs & edge classes
  dev["Developer Push"]:::anchor
  subgraph ci ["CI Verification"]
    lint["Static Lint"]
    tests["Test Suite"]
    scan["SBOM & Vuln Scan"]
    reg[("OCI Registry")]
  end
  subgraph cd ["Progressive Rollout"]
    staging["Staging Cluster"]
    canary["Canary · 10%"]
    prod["Production Fleet"]
  end
  obs["Metrics & Alerts"]

  dev e1@-->|git tag| lint
  lint e2@-->|pass| tests
  tests e3@-->|sign image| reg
  tests e4@-->|audit| scan
  reg e5@-.->|deploy| staging
  staging e6@-->|smoke ok| canary
  canary e7@-->|promote| prod
  canary e8@-.->|SLO burn| obs
  prod e9@-.->|OTel traces| obs

  class e1 trigger
  class e2,e3 build
  class e4 security
  class e5,e6,e7 rollout
  class e8,e9 telemetry`,
  },
  {
    id: 'uml-class',
    label: 'UML Class',
    desc: 'Domain model (Mermaid classDiagram)',
    preset: 2,
    routing: 0,
    d2: `classDiagram
  %% UML Class diagram with stereotypes, compartments & markers
  namespace Commerce {
    class PaymentGateway {
      <<interface>>
      +charge(amount: Money) Receipt
      +refund(txId: UUID) bool
    }
    class StripeGateway {
      -apiKey: string
      +charge(amount: Money) Receipt
      +refund(txId: UUID) bool
    }
    class Order {
      +id: UUID
      +status: OrderStatus
      +total() Money
      +confirm() void
    }
    class LineItem {
      +sku: string
      +qty: int
      +unitPrice: Money
    }
  }
  class BaseEntity {
    <<abstract>>
    +id: UUID
    +createdAt: Timestamp
  }
  class Customer {
    +email: string
    +tier: Tier
  }

  Order --|> BaseEntity : extends
  Customer --|> BaseEntity : extends
  StripeGateway ..|> PaymentGateway : implements
  Order "1" *-- "1..*" LineItem : contains
  Customer "1" o-- "0..*" Order : places
  Order ..> PaymentGateway : settles via`,
  },
  {
    id: 'uml-component',
    label: 'UML Component',
    desc: 'Subsystems & interfaces (Mermaid)',
    preset: 2,
    routing: 0,
    d2: `flowchart LR
  %% UML Component diagram with <<component>> & <<interface>> stereotypes
  web["<<component>>\\nWeb Storefront"]:::anchor
  subgraph checkout ["<<subsystem>> Checkout"]
    icart["<<interface>>\\nICartAPI"]
    cart["<<component>>\\nCart Service"]
    pricing["<<component>>\\nPricing Engine"]
    orders_db[("<<database>>\\nOrders DB")]
  end
  subgraph payments ["<<subsystem>> Payments"]
    ipay["<<interface>>\\nIPaymentPort"]
    psp["<<component>>\\nPSP Adapter"]
    ledger[("<<database>>\\nLedger DB")]
  end
  bus[/"<<component>>\\nEvent Broker"/]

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
  class e8,e9 async-event`,
  },
  {
    id: 'uml-deployment',
    label: 'UML Deployment',
    desc: '3D devices & artifacts (Mermaid C4)',
    preset: 2,
    routing: 0,
    d2: `C4Deployment
  %% UML Deployment diagram with 3D <<device>> & <<execution environment>> nodes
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
  Rel(worker, pg, "Settlement", "sql")`,
  },
];
