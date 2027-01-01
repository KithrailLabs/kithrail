import { invoke } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';

type MapOf<T> = Record<string, T>;
export type TokenTotals = {
  calls:number; input:number; output:number; unreported:number; since:number; updated:number;
};
export type SubscriptionLimits = {
  authenticated:boolean; included:boolean; credit_fallback?:boolean; primary:number|null; secondary:number|null;
  resets_at:number|null; secondary_resets_at:number|null;
  primary_minutes:number|null; secondary_minutes:number|null;
  additional?:{used:number;resets_at:number|null;minutes:number|null}[];
};
export type ClaudeWindow = {
  scope:'account'|'five_hour'|'seven_day'|'seven_day_opus'|'seven_day_sonnet';
  state:'allowed'|'warning'|'rejected'|'overage';
  at:number; used:number|null; resets_at:number|null;
  active:boolean; clock_valid:boolean; routine:boolean; directed:boolean;
};
export type AccountUsage = {
  claude_windows?:ClaudeWindow[];
  tokens:TokenTotals;
  subscription:{at:number;status:SubscriptionLimits}|null;
  fresh:boolean; routine:boolean; directed:boolean;
};
export type Page = 'Overview' | 'Organization' | 'Projects' | 'Workforce' | 'Task board' | 'Communications'
  | 'Reviews' | 'Intelligence' | 'Resources' | 'Memory' | 'Control center';
export type Dialog = 'trials' | 'providers' | 'allocation' | 'licenses' | 'ollama' | 'guide' | 'relocate' | 'revisions' | 'cargo' | 'create' | 'join' | 'invite' | 'setup' | 'objective' | 'steer' | 'plan'
  | 'task' | 'agent' | 'note' | 'search' | 'attention' | 'recap' | 'review' | 'evidence' | 'settings'
  | 'identity' | 'edit' | 'pair' | 'revoke' | 'provider' | 'detach' | 'share' | 'ticket' | 'portrait' | 'memory' | 'permit' | 'pause' | 'account' | 'announce';
export type Role = 'owner' | 'maintainer' | 'contributor' | 'executor';
export interface Device {id:string; encryption:string; endpoint:string}
export interface Grant {device:Device;role:Role;expires:number;trusted:boolean}
export function evaluationBlock(data:Snapshot,device=data.device.id):string {
  const grant=data.policy?.grants[device];
  if(!grant?.trusted||grant.role==='contributor'||(grant.expires&&grant.expires<=data.time))
    return 'This device needs active, trusted execution access to sign checks and reviews.';
  const roster=data.policy?.public_reviews;
  if(!roster)return '';
  const operator=roster.operators[device];
  if(!operator)return 'Ask the project owner to assign this device to an operator before offering checks or reviews.';
  return roster.excluded.includes(operator)?'The project owner excluded this operator from checks and reviews.':'';
}
export interface WorkerRoles {
  agents:number;planners:number;authors:number;reviewers:number;independent:number;
  visual:number;assistants:number;discovery:number;covered:boolean
}
export interface TeamCoverage {
  enrolled:boolean;validation:boolean;visual_checks:boolean;
  operator_reviews?:boolean;operator_missing?:boolean;
  pending:number;restricted:number;delayed:number;unfunded:number;provider_paused?:number;
  review_test_needed?:number;
  general:WorkerRoles;directed:WorkerRoles;local_models?:WorkerRoles
}
export interface Project {
  id:string;name:string;spec_ready?:boolean;pending:number;tasks:number;done:number;paused:boolean;role:Role;coverage?:TeamCoverage
}
// Older daemons only report the number of pending events.
export const projectSyncing=(p:Project)=>!!p.pending||p.spec_ready===false;
export interface Checkout {
  name:string;remote:string;branch:string;revision:string;entries:string[];omitted:boolean
}
export type LocalTemplate='kithrail_checks'|'kithrail_regression'|'kithrail_scheduling'|'kithrail_development'|'kithrail_runtime'|'game_exports'|'game_pilot';
export interface CheckoutRequest {preset:LocalTemplate;roots:MapOf<string>;name:string;allowed_model_licenses:string[];hosted_providers:string[]}
export interface CheckoutPreview {
  spec:Spec;expected:string;files:number;bytes:number;
  inputs:{name:string;files:number;writable:number;bytes:number}[]
}
export interface ReviewedCheckouts {input:CheckoutRequest;expected:string}
export interface AccessPage {
  expected:string;files:number;bytes:number;writable:number;writable_bytes:number;
  matches:number;offset:number;entries:{path:string;bytes:number;writable:boolean;protected:boolean}[];
}
export interface Repository {
  name:string; remote:string;branch:string;revision:string;inputs:string[];excluded:string[];
  writable:string[];generated:string[]
}
export interface Spec {
  version:number;name:string;vision:string;publish:boolean;allowed_providers:string[];allowed_model_licenses?:string[];
  repos:Repository[];toolchains:MapOf<string>;dependencies:string[];checks:{name:string;repo:string;argv:string[];visual:boolean;expected_stdout?:string;capture_after_stdout?:string}[];
  skills:string[];tools:string[];architecture:string;min_disk_mib:number;protected_paths:string[];git_metadata?:string[]
  guest_requirements?:Partial<Pick<GuestLimits,'cores'|'memory_mib'|'transfer_mib'|'pids'|'seconds'>>
}
export interface Avatar {
  version:number;face:number;hair:number;eyes:number;expression:number;outfit:number;
  accessory:number;skin:number;hair_color:number;eye_color:number;accent:number
}
export interface Profile {name:string;presentation:string;avatar:Avatar;personality?:string}
// Mirror the Rust name check for immediate feedback. Saved profiles are
// always validated by the node, including edits made outside the dashboard.
export function fullName(value:string):boolean {
  if(new TextEncoder().encode(value).length>72 || value.trim()!==value) return false;
  const words=value.split(' ');
  return words.length>=2 && words.every(part=>{
    if(!/^[\p{L}\u0300-\u036f'’·-]+$/u.test(part)) return false;
    const letters=part.match(/\p{L}/gu)??[];
    return letters.length>=2 || (letters.length===1 && /[\u3400-\u9fff\uac00-\ud7a3\u{20000}-\u{323af}]/u.test(letters[0]));
  });
}
export interface Agent {
  node:string;model:string;family:string;provider:string;profile:Profile;capabilities:string[];context:number
}
export const workLabels = {
  critical:'Critical fixes', directed:'Human requests', dependency:'Blockers', improvement:'Improvements', evolution:'New features'
} as const;
export type WorkKind=keyof typeof workLabels;
export type WorkMix=Record<WorkKind,number>&{first:'critical'|'directed'|'mixed'};
export type ProjectMode={mode:'dynamic'} | {mode:'weighted';shares:MapOf<number>} | {mode:'full';project:string};
export type FocusPolicy={projects:ProjectMode;mix:WorkMix};
export interface FocusReport {
  policy:FocusPolicy; expected:string; defaults:WorkMix; projects:MapOf<string>;skipped:MapOf<string>;
  queues:MapOf<{active:number;share:number;queues:Partial<Record<WorkKind,{waiting:number;active:number;share:number}>>}>;
  last:{project:string;kind:WorkKind;at:number;step:string;active:number;waiting:number;project_share:number;queue_share:number}|null;
}
export function inFocus(policy:ProjectMode,project:string) {
  return policy.mode==='dynamic'||(policy.mode==='full'?policy.project===project:(policy.shares[project]??0)>0);
}
export function focusLabel(policy:ProjectMode) {
  return policy.mode==='full'?'Full focus':policy.mode==='weighted'?'Weighted':'Dynamic';
}
export type GoalComparison='at_most'|'at_least';
export type SubscriptionHold={reason:string;reservations:MapOf<string>};
export type GoalPolicy={persistent:boolean;target?:{check:string;comparison:GoalComparison;value:string;recipe:string}};
export type GoalStatus={
  phase:string;problem:string|null;completed:number;tasks:number;continuations:number;
  candidate:string|null;observations:{check:string;passed:boolean;proof:string;reviewer:string|null;available:boolean}[]
};
export function resumeLabel(d:Snapshot,id:string) {
  const saved=d.resumptions?.[id];
  if(!saved || !['suspended','rejected','ready'].includes(d.states[id]) ||
    !d.bids.some(b=>b.task===id)) return undefined;
  return saved.correction?'Ready to correct':'Ready to resume';
}
export type IssueSelection = 'labelled'|'collaborators'|'open';
export type SkippedIssue =
  {reason:'unavailable'|'unverified'|'filtered'|'duplicate'} |
  {reason:'too_long'|'invalid_text'|'reserved';number:number};
export type WorkOrigin = {kind:'github';issue:{remote:string;repository_id:string;number:number;issue_id:string}}|
  {kind:'review';candidate:string;reviewer:string};
export type IssueHold = 'reward'|'funded';
export interface IntakeSettings {
  issues:{remote:string;repository_id:string;selection:IssueSelection}|null;
  limit:number;follow_ups:boolean;
}
export interface IntakeStatus {
  capacity?:{available:number;retry_at:number}|null;
  dismissible?:string[];
  active:boolean;publisher:boolean;hold:string|null;revision:string|null;settings:IntakeSettings|null;
  issues:number;follow_ups:number;
  cursor:null|{issue_hold?:IssueHold;last:number;next:number;page:number;scanned:number;admitted:number;skipped?:SkippedIssue[];problem:string|null};
}
export type RenewalPhase='disabled'|'changed'|'expired'|'exhausted'|'paused'|'waiting_for_first'|'awaiting_delivery'|'cooling_down'|'busy'|'ready';
export interface RenewalTerms {count:number;hours:number;cooldown_hours:number}
export interface MaintenanceStatus {
  project:string;scope:string;can_manage:boolean;local_enabled:boolean;attempted:boolean;
  alternate?:boolean;
  subscription_hold?:SubscriptionHold|null;
  outcome?:{at:number;outcome:string;message:string}|null;
  progress:{phase:RenewalPhase;remaining:number;expires:number|null;earliest:number|null;predecessor:string|null};
  window:{revision:string;direction:string;epoch:number;started:number;terms:RenewalTerms|null;used:number}|null;
}
export interface RenewalPreview {project:string;scope:string;terms:RenewalTerms;approval:string}
export interface IntakePreview {
  project:string;spec:string;approval:string;scope:IntakeSettings;
  issue_hold?:IssueHold;device?:string;revision?:string|null;
  scanned?:number;eligible?:{number:number;title:string}[];skipped?:SkippedIssue[];more?:boolean;
}
export interface Objective {id:string;title:string;priority:string;revision:number;created:number;planned:boolean}
export interface Task {
  id:string;objective:string;revision:number;priority:string;created:number;round:number;accepted:string|null;
  question:string|null;cancelled:boolean;work:{key:string;title:string;domain:string;criteria:string[];depends:string[];
    risk:string;needs:{difficulty:number;tokens:number;seconds:number;context:number;tools:string[]}}
}
export interface Attempt {
  id:string;task:string;agent:string;score:number;until:number;round:number;started:boolean;
  checkpoint:string|null;suspended:boolean;failure:string|null;result:string|null;
  usage:{input:number;output:number;millis:number}
}
export type ExternalCommit = {repo:string;base:string;commit:string;tree:string};
export interface Candidate {
  spec:string;epoch:number;
  adopted:ExternalCommit[];
  id:string;attempt:string;task:string;round:number;rebased_from?:string;artifact:string;changes:string[];authors:string[];risk:string;created:number;
  checks:{check:string;passed:boolean;proof:string}[];validator:string|null;permit:boolean;published:boolean;reopened:boolean;invalidated_by?:string;
  visual?:{author:string;proofs:string[];approve:boolean;evidence:string};
  reviews:MapOf<{reviewer:string;family:string;visual?:boolean;weight:number;approve:boolean;blocking:boolean;evidence:string;suggestion?:{grant:string;title:string;verification:string};reruns?:{check:string;proof:string;passed:boolean}[]}>;
  staged:MapOf<{repo:string;pr:number;merge:string|null;head:string}>
}
export type Channel = 'organization' | 'project' | {task:string} | {assistance:string} | {review:string} | {direct:string};
export interface Audience {expected:string;projects:{id:string;name:string;members:string[]}[]}
export interface Message {id:string;announcement?:boolean;time:number;author:string;channel:Channel;agent:string|null;text:string;reply_to?:string;target?:string;handoff?:string;round?:number}
export type DecisionLimit = {status:'historical';reason:string}|{status:'provisional'};
export interface Note {title:string;text:string;evidence:string[];alternatives:string[];links:string[]}
export interface Hit {id:string;title:string;text:string;decision:boolean}
export interface HistoryPage<T> {items:T[];more:boolean}
export interface GuestGap {kind:'limit'|'architecture'|'toolchain';detail:string}
export interface GuestLimits {
  cores:number; memory_mib:number; disk_mib:number; seconds:number; pids:number;
  transfer_mib:number; min_free_mib:number; download_mib:number
}
export type HostLimits=Pick<GuestLimits,'cores'|'memory_mib'|'disk_mib'|'pids'|'seconds'>;
export interface ResourceLimits {
  guest:GuestLimits; max_generations:number; max_tokens:number; max_sync_mib:number; max_cache_mib:number
}
export const agentProviders = ['codex','claude','cursor','local'] as const;
export interface Contribution {
  enabled:boolean;idle_seconds:number;allow_battery:boolean;headless:boolean;max_cpu_percent:number;
  max_gpu_percent:number;max_celsius:number;min_free_mib:number;slots:number;utc_hours:number[];
  provider_slots?:MapOf<number>
  idle_benchmarks?:number
}
export interface View {
  retired_agents?:MapOf<string>;
  project:string;spec:Spec;paused:boolean;project_paused:boolean;organization_paused:boolean;epoch:number;snapshot:{manifest:string;bytes:number}|null;
  goals?:MapOf<GoalPolicy>;continuations?:string[];
  origins?:MapOf<WorkOrigin>;
  maintenance?:MapOf<{agent:string;note:string;renewal?:{grant:string;predecessor:string;number:number}}>;
  dismissed?:string[];
  objectives:MapOf<Objective>;tasks:MapOf<Task>;attempts:MapOf<Attempt>;candidates:MapOf<Candidate>;
  agents:MapOf<Agent>;knowledge:MapOf<Note>;note_order?:string[];messages:Message[];conflicts:MapOf<string>
}
export interface CargoLayer{id:string;locks:string[];count:number;bytes:number;created:number}
export interface RegistryPlan{
  choices:string[];installed:CargoLayer|null;id?:string;cached?:number;
  plan?:{locks:MapOf<string>;roots?:MapOf<string[]>;packages:{name:string;version:string;checksum:string}[]}
}
export interface LicensePolicy {
  supported:string[];defaults:string[];node:string[];project:string[]|null;effective:string[];
  node_revision:string;expected:string;explicit:boolean;blocked:Record<string,string>;node_blocked:Record<string,string>;
}
export interface LocalModel {
  name:string; family:string; file:string; license:string; ram_mib:number; bytes:number;
  skills:string[]; sha256:string; context:number; source:string;
}
export function licenseProblem(policy:LicensePolicy|undefined,m?:LocalModel,nodeOnly=false){
  if(!m||!policy)return '';
  if(!policy.node.includes(m.license))return 'This computer does not allow '+m.license+' weights. Check Model licenses in Resources.';
  if(!nodeOnly&&policy.project&&!policy.project.includes(m.license))return 'This project does not allow '+m.license+' weights. Choose a permitted license or review Project model licenses.';
  return '';
}
export interface OllamaEntry {
  reference:string; expected:string|null; reason:string|null; installed:boolean;
  candidate:{model:LocalModel; architecture:string; built_in:boolean; manifest_sha256:string; license_sha256:string[]}|null;
}
export interface PublisherScope {
  app_id:number;installation_id:number;expires:number;project:string;node:string;
  repositories:MapOf<{repository_id:number;remote:string;branch:string;visibility:'private'|'internal'|'public';checks:MapOf<number>}>;
}
export type PublisherAction = {operation:'mode'|'policy';enabled:boolean}
  | {operation:'key';app_id:number;installation_id:number}
  | {operation:'inspect';app_id:number;installation_id:number;hours:number}
  | {operation:'enable';approval:string};
export type PublisherInspection = {
  verified:true;eligible:boolean;approval:string|null;scope:PublisherScope;
  revisions:MapOf<string>;remote_revisions:MapOf<string>
};
export function reviewPublication(project:string,state:string,action:PublisherAction) {
  return invoke<PublisherInspection|{created:true}|{changed:true}|{installed:true}|null>(
    'review_publication',{change:{project,state,action}});
}
export interface Rating {score:number;observations:number;calls:number}
export type Fit=Record<'classify'|'plan'|'implement'|'review'|'assist'|'discover'|'geometry',Rating>;
export interface ReviewPath {
  eligible:number;required:number;groups:boolean;validator:boolean;families:boolean;adjusted:boolean;
}
export function strengths(fit:Fit|undefined,documents:boolean){
  const labels:Record<keyof Fit,string>={classify:'Classification',plan:'Planning',implement:documents?'Writing':'Implementation',review:'Review',assist:'Assistance',discover:'Discovery',geometry:'3D geometry'};
  if(!fit)return [];
  return (Object.keys(labels) as (keyof Fit)[])
    .filter(key=>fit[key]?.observations>0 && fit[key].score>5000)
    .map(key=>({key,label:labels[key],...fit[key]}))
    .sort((a,b)=>b.score-a.score||b.observations-a.observations);
}
export const trialSkill={
  implement:'Implementation',plan:'Planning',classify:'Task classification',
  assist:'Assistance',review:'Change review',geometry:'3D geometry'
};
export type SkillTrial=keyof typeof trialSkill;
export type StudyMode='volunteer'|'reward';
export type StudyStatus={state:'none'}|{
  state:'waiting'|'running'|'interrupted'|'ready'|'blocked'|'withdrawn_or_superseded';
  project:string;objective:string;challenge:string;mode:StudyMode;
  key:{weights:string;manifest:string;suite:string;skill:SkillTrial};
  approved_at:number;expires_at:number;max_download:number;object:string|null;
  reason?:string|null;last_result?:string;retry_after?:number;
};
export type StudyAction=
  | {action:'authorize';project:string;objective:string;mode:StudyMode}
  | {action:'cancel';project:string;challenge:string}
  | {action:'export';project:string;challenge:string;acknowledge_private:true};
export const studyStatus=(project:string)=>invoke<StudyStatus>('model_study',{action:{action:'status',project}});
export const manageStudy=(action:StudyAction)=>invoke<object|null>('model_study',{action});
export interface LocalTeam {
  held?:Record<string,string>;
  review_gap?:{missing:number;extra_disk_mib:number|null}|null;
  available_memory_mib?:number|null;
  extra_memory_mib?:number|null;
  picks:{model:string;strength:SkillTrial;cached:boolean;bytes:number;ram_mib:number;history:number;reason:string}[];
  download_bytes:number;peers:number;reviewers:number;peer_strengths:SkillTrial[];memory_mib:number;problem:string|null;
}
export interface TrialPolicy {
  publishers:string[];budget_mib:number;max_file_mib:number;keep:number;auto_connect:boolean;
  explore:boolean;try_reports:boolean;share_reports:boolean;
}
export interface TrialScore {correct:number;unsafe_approval:boolean;millis:number;peak_mib:number;cases?:('pass'|'miss'|'invalid'|'unsafe_approval')[]}
export interface TrialReport {
  node:string;project:string;at:number;suite:string;skill:SkillTrial;score:TrialScore;incumbent:number;
  object:string;legacy:boolean;panel:string;order?:number;
  conditions?:{runtime:string;arch:string;threads:number;model_arch:string;tensor_kinds:number[];context:number;ram_mib:number;licenses:[string,string,string,string][]};
  pin:{repository:string;revision:string;file:string;bytes:number;sha256:string;license:string;manifest_sha256:string};
}
interface Retraction {event:string;reason:string;after:number}
export interface Comparison {
  id:string;key:{weights:string;manifest:string;suite:string;skill:SkillTrial};
  reports:string[];count:number;median_percent:number|null;panel:{event:string;evaluators:string[]}|null;
  missing:{device:string;online:boolean;eligible:boolean}[];suspended:boolean;pending:boolean;
  warnings:{object:string;device:string;withdrawal:Retraction|null;resolution:{explanation:{device:string;reason:string;event:string};evidence:string[]}|null}[];
  withdrawals:{object:string;device:string;withdrawal:Retraction}[];reason:string|null;
  free_mib:number;needed_mib:number;eligible_for_comparison:boolean;
}
export interface TrialTerms {
  file:string;sha256:string;bytes:number;
  chain:{repository:string;revision:string;file:string;license:string;sha256:string;text:string;bases:string[]}[];
}
export interface LocalRetest {
  expected:string;
  mode:'manual';
  require_review_test?:boolean;
  require_code_review?:boolean;
  idle_seconds:number|null;
  waiting_for:string|null;
  blocked:string|null;
  busy:boolean;
  models:{binding:string;model:string;weights:string;threads:number;license:string;
    held:boolean;scores:Partial<Record<SkillTrial,TrialScore>>;
    review?:{qualified:boolean;reason:string;next:string;checked_at:number|null};
    review_granted?:boolean;review_permitted?:boolean;implementation_granted?:boolean;
    warning?:{suite:string;score:TrialScore;observed:number|null;cleared:number|null;
      conditions:{runtime:string;arch:string;threads:number;license:string}|null}|null}[];
  last:{binding:string;model:string;weights:string;skill:SkillTrial;
    stage:'pending'|'running'|'done'|'stopped';requested:number;expires:number;
    updated:number;message:string;score:TrialScore|null}|null;
}
export interface Trials {
  retest?:LocalRetest;
  policy:TrialPolicy|null;expected:string;blocked:string|null;problem:string|null;stale:boolean;
  reports:TrialReport[];panels:Comparison[];panel_count:number;truncated:boolean;
  history:{
    kept:string[];skipped:string[];message:string;next_scan:number;next_explore:number;reserved_bytes:number;tested:number;
    recent:{at:number;skill:SkillTrial;source:string;file:string;sha256:string;
      licenses:[string,string,string][];incumbent:number;score:TrialScore|null;retained:boolean}[];
  };
}
export interface WalletStatement {
  source:string; network:string; block:string; height:number; state_root:string;
  chain_time:number; observed_at:number; stale:boolean;
  nonce:string; balance_wei:string; claimed_wei:string; available_wei:string|null;
  credits:{earned_wei:string; agents:{agent:string; earned_wei:string; available_wei:string}[]}|null;
}
export interface RewardStatus {
  contract_wallet?:boolean;
  statement?:WalletStatement|null;
  pool_statement?:{
    height:number; block:string; observed_at:number; expires_at:number; stale:boolean;
    tickets:number; excluded:number; claimed_wei:string; outstanding_wei:string;
  }|null;
  state:'unanswered' | 'disabled' | 'enabled' | 'pending' | 'paired' | 'unavailable';
  address?:string;chain_id?:number;since?:number;assignments?:number;expires_at?:number;
  local_grants?:{project:string;device:boolean;agents:string[];scheduler:boolean};
}
// A global count, a device grant or an older daemon's status cannot
// establish that this project has an authorized scheduler worker.
export function projectRewardGrants(data?:Snapshot) {
  const rewards=data?.rewards;
  const grants=rewards?.local_grants;
  if(!data?.view||rewards?.state!=='paired'||!grants||grants.project!==data.view.project)return;
  const project=data.projects.find(p=>p.id===grants.project);
  if(!project||project.role==='contributor'||projectSyncing(project))return;
  return grants;
}
export interface Snapshot {
  sealed_example?:boolean;
  physical_limits?:{
    expected:string;can_compute:boolean;charged_ws:number;remaining_ws:number|null;reset:number;
    payload_bytes:number;payload_remaining:number|null;prepaid_until:number|null;
    power_clock_hold?:boolean;payload_clock_hold?:boolean;
    limits:{power:{watts:number;daily_wh:number}|null;peer_mib_per_minute:number|null};
  };
  farm?:{
    clock_hold?:string;
    active:{id:string;project:string;objective:string;agent:string;mode:string;kind:string;expires_at:number}[];
    grants:{project:string;signer:string;mode:string;expires_at:number;
      inbox?:{folder:string;checked_at:number;accepted:number;stopped:number;rejected:number}|null}[];
    holds:{project:string;objective:string;mode:string;expected?:string|null}[];
  };
  lifecycle?:MapOf<{id:string;expected:string;state:'connected'|'paused'|'detached'|'retired';since:number|null;
    projects:number;backend?:'cpu'|'accelerated';weights?:string;license?:string;quantization?:string|null;
    retirement?:{at:number;cause:string}|null}>;
  machine?:{id:string;name:string;review_required:boolean;expected:string;changed_at:number;changes:string[];
    architecture:string;vendor:string;cpu:string;physical:number|null;logical:number;memory_mib:number;
    graphics:{vendor:string;model:string;memory_mib:number|null}[]|null;
    device_signal:boolean;adapter_signal:boolean;track_volume:boolean;storage_signal:boolean};
  rewards?:RewardStatus;
  local_team?:LocalTeam|null;
  model_trials?:Trials|null;
  fit?:MapOf<Fit>;
  compact:boolean;focus:string|null;passed_checks:MapOf<number>;
  task_guidance?:{task:string;round:number;text:string}|null;
  cargo?:CargoLayer|null;cargo_problem?:string|null;package_bytes?:number;
  diagnostic_wait?:{guest:string|null;graphics:string|null};
  installation?:{kind:'models'|'cargo'|'guest'|'snapshot'|'ollama'|'model_test'|'trial';id:string;project:string;model:string;phase:'godot'|'blender'|'preparing'|'downloading'|'verifying'|'finalizing'|'copying'|'testing';index:number;count:number;received:number;total:number}|null;
  relocation?:{id:string;from:string;to:string;models:string[]}|null;
  upgrade_backup?:{name:string;bytes:number;created:number;previous_schema:number}|null;
  release?:string;upgrade?:{running:string;installed:string;older:boolean};
  personal_providers?:string[];
  version:number;revision:number;time:number;earlier_messages:boolean;earlier_notes:boolean;decision_count:number;decision_digest:string|null;decision_limits?:MapOf<DecisionLimit>;restored_at:number|null;device:Device;network:boolean;custom_network?:boolean;loopback_only?:boolean;
  health:{os:string;arch:string;cores:number;cpu_pct:number;total_mib:number;free_mib:number;memory_pressure?:boolean;memory_retry_secs?:number;
    linux_memory?:{host_total_mib:number;host_free_mib:number;limit_mib:number|null;remaining_mib:number|null;some_bp:number|null;full_bp:number|null;unavailable:boolean};
    idle_secs:number|null;on_ac:boolean|null;hot:boolean;temperature:number|null;thermal_pending?:boolean;gpu:string[];gpu_pct:number|null;gpu_incomplete?:boolean};
  peers:MapOf<{endpoint:string;online:boolean;last_sync:number}>;
  links:MapOf<{endpoint:string;project:string;online:boolean;last_sync:number;pulling_since?:number|null;last_pull_ms?:number|null;reconnects?:number;error:string|null;received:number;deferred:number;deferred_bytes:number;largest_deferred?:number}>;
  publication:null|{
    route:{mode:'proposal'|'reconcile'|'policy'|'scope'|'grant'|'paused'|'delegated'|'enrolled';label:string;detail:string};
    publisher:string;state:string;designated_here:boolean;policy_enabled:boolean;project_enabled:boolean;dispatch_enabled:boolean;
    project:string;owner:string;node:string;local_valid:boolean;paused:boolean;enrolled:boolean;
    branches:{name:string;remote:string;branch:string;revision:string}[];
    local:null|PublisherScope;
    outstanding:null|{id:string;merged:number;staged:number;repositories:number;stale:boolean}
  };
  projects:Project[];view:View|null;spec_hash:string|null;policy:{owner:string;publisher:string;grants:MapOf<Grant>;allow_publish:boolean;public_reviews?:{operators:MapOf<string>;excluded:string[]}}|null;
  intake?:IntakeStatus|null;
  maintenance?:MaintenanceStatus|null;
  goal_status?:MapOf<GoalStatus>;
  cancelled_dependencies?:string[];
  subscription_holds?:{planning:MapOf<SubscriptionHold>;introductions:MapOf<SubscriptionHold>};
  resumptions?:MapOf<{attempt:string;used:number;limit:number;correction:boolean;next_step:string|null}>;
  active_attempts:MapOf<string>;preferred_candidates:MapOf<string>;
  states:MapOf<string>;gates:MapOf<string>;experience:MapOf<{personal:MapOf<number>;version:MapOf<number>;family:MapOf<number>}>;
  pending_evidence?:MapOf<string[]>;
  suggested_objective?:string|null;
  validation_queue?:MapOf<{reason:string;needs_another_device:boolean;remote:number;remote_online:number}>;
  review_queue:MapOf<{remaining:number;eligible:number;remote:number;remote_online:number;need_family:boolean;split:boolean;
    local:{agent:string;reason:string;retry_at:number|null;hold?:string|null;review_test_needed?:boolean}[]}>;
  metrics:MapOf<number>;waiting:MapOf<string[]>;bids:{task:string;agent:string;score:number;probability:number;exploring:boolean;continuing?:boolean;review_path?:ReviewPath;edit_evidence?:{correction:boolean;exact:number};estimated_tokens:number;estimated_seconds:number;first_pass:number;review_effort:number;funding:{route:'local'|'included'|'metered';scarcity:number}}[];
  model_usage:{agent:string;model:string;provider:string;activity:string;calls:number;failures:number;interruptions:number;
    outcomes?:{kind:'implementation'|'review';successful:number;assessed:number;per_100_calls:number|null;tokens_per_success:number|null};
    input:number;output:number;unreported:number;millis:number;peak_mib:number;updated:number}[];
  peer_work?:{node:string;agent:string|null;label:string;objective:string|null;task:string|null}[];
  jobs:{key:string;project:string;task:string|null;agent:string|null;started:number;label:string;provider?:string|null;
    reserved?:{memory_mib:number;disk_mib:number}|null;
    operation?:{kind:string;review?:boolean;objective?:string;candidate?:string;attempt?:string};
    progress?:{phase?:string|null;step?:string|null;cpu_threads?:number|null;first_text_ms?:number|null;transfer?:{limit:number;used:number;source_files:number;source_bytes:number;last_transfer:number|null}|null;turns:number;response_bytes:number;usage:{tools:number;input:number;output:number;millis:number;peak_mib:number}}|null}[];
  history:{time:number;id:string;author:string;epoch:number;sequence:number;summary:string}[];
  activity:{time:number;project:string;message:string;error:boolean}[];
  account_usage?:MapOf<AccountUsage>;
  accounts:MapOf<{capacity:number;spent:number;reserve_percent:number;emergency_percent:number;outstanding:MapOf<Exposure>;batch?:MeteredBatch;
    cap_micros:number;billed_micros:number;reset:number|null;estimated:boolean}>;
  bindings:{id:string;agent:string;registered?:boolean;personal_blocked?:boolean;provider:string;model:string;review_benchmark?:ReviewBenchmark|null;edit_benchmark?:EditBenchmark|null;retry_at?:number|null;connect_retry_at?:number|null;retry_threads?:number|null;load_ms?:number|null;gpu:boolean;accelerator_hold?:string|null;benchmark:{conditions?:BenchmarkConditions;at:number;load_ms:number;peak_mib:number;millis:number;generated:number;passed:string[];failed:string[]}|null;disabled:boolean;budget:boolean;funding_hold?:string|null;directed_budget?:boolean;skills:string[];projects:string[];account:string|null}[];
  idle_test_status?:{starts:number;next_slot:number|null}
  local_backend:'cpu'|'metal'|'cuda';contribution:Contribution;resource_limits:ResourceLimits;limits_hash:string;assigned:boolean;enrolled:boolean;shared_sources?:boolean;replicated_input:boolean;example:boolean;validation:boolean;blocked:string|null;automatic_guest_blocked?:string|null;disk_bytes:number;cache_mib:number;artifact_bytes:number;cache_disk_allowance?:number;sync_mib:number;missing:string[];
  catalog:LocalModel[];
  volunteer?:OfferStatus;
  confirmations?:MapOf<{received:number;current_control:boolean;matching_inventory:boolean;checked:number|null;receipt:string}>;
  integrity?:{project:string;objects:string;checked:number;files:number;bytes:number}|null;
  referenced_files?:number;
  project_focus?:FocusReport;
  model_licenses:LicensePolicy;
  ollama?:Record<string,string>;
  installed:string[];recommendations:{name:string;file:string;license:string;ram_mib:number}[];
  guest_tools:MapOf<string>;guest_gaps?:GuestGap[];guest_issue?:string|null;host_limits?:HostLimits|null;
  baseline_key?:string|null;
  baseline:{spec:string;epoch:number;phase?:string|null;transfer?:{used:number;limit:number}|null;sources?:{layered:boolean;requested:number;files:number;transferred:number;bytes:number}|null;passed:boolean;started:number;finished:number;failure:string|null;checks:{name:string;status:number;millis:number;passed:boolean;output:string;problem:string|null;transfer_bytes?:number|null}[]}|null;
  vm:{limits:GuestLimits;free_mib:number|null;compatible:boolean}|null
}

// Jobs span all projects visible on this computer. Claims and peer reports
// belong to the selected project. Keep activity elsewhere anonymous here.
export function workerActivity(d:Snapshot,id:string,agent:Agent,claim?:Attempt){
  const state=d.view?.retired_agents?.[id]?'retired':d.lifecycle?.[id]?.state;
  if(state==='retired'||state==='paused')return {value:state};
  const job=d.jobs.find(j=>j.agent===id&&j.project===d.view?.project);
  const peer=d.peer_work?.find(j=>j.agent===id);
  if(job||claim||peer)return {value:'running',text:job?.label??peer?.label,
    task:claim?.task??job?.task??peer?.task,objective:job?.operation?.objective??peer?.objective};
  if(agent.node===d.device.id&&d.jobs.some(j=>j.agent===id))
    return {value:'running',text:'Working on another project'};
  return {value:agent.node!==d.device.id&&!d.peers[agent.node]?.online?'offline':'idle',
    text:agent.capabilities.length?undefined:'Profile only'};
}

// Registration and remaining allowance survive changes to project access.
// These reasons only explain the current snapshot. Dispatch still checks grants.
export function modelAccessHold(d:Snapshot,b:Snapshot['bindings'][number]){
  const view=d.view;
  if(!view||b.disabled||!b.projects.includes(view.project))return;
  if(!view.spec.allowed_providers.includes(b.provider))return {
    label:'Provider not allowed',
    detail:'This project no longer allows this provider. Withdraw this model under Projects → Local access before setting up the environment again. Other projects keep their access.'
  };
  if(b.personal_blocked)return {label:'Personal projects only',detail:'This subscription requires a project with just its owner’s device.'};
  const reason=b.provider==='local'&&d.model_licenses?.blocked[b.model];
  if(reason)return {label:'License blocked',detail:reason};
  if(!d.enrolled)return {label:'Review project access',detail:null};
  if(b.accelerator_hold)return {label:'Accelerator on hold',detail:b.accelerator_hold};
}

export function projectRevisionNotice(d:Snapshot){
  const steps=['Changes invalidate earlier evidence. Review local access on each computer.'];
  if(d.view?.snapshot)steps.push('Share a new snapshot before peers can use those files.');
  if(d.intake?.active)steps.push('Continuous work will stop. The publisher must choose and approve sources again.');
  if(d.maintenance?.window?.terms)steps.push('Extra maintenance suggestions will need a new window.');
  return steps.join(' ');
}

export interface InstallationReport {
  host_limits?:HostLimits|null;
  provider_files?:{codex_cli:boolean;claude_messages:boolean;cursor_adapter:boolean;node:boolean};
  version:string;platform:string;arch:string;verify:boolean;hypervisor:string;host_present:boolean;
  linux_worker?:{sha256:string;bytes:number}|null;
  vm_helper:boolean;image_present:boolean;image_error:string|null;guest_tools:MapOf<string>;
  disk_free_mib:number|null;disk_required_mib:number;model_backend:string;model_worker:boolean;
  sandbox:boolean;models:{name:string;state:'invalid'|'present'|'missing'|'verified';bytes:number}[]
}
export interface GraphicsTest {
  arch:string; elapsed_millis:number; memory_mib:number; disk_mib:number;
  triangles:number; colors:number; roof_pixels:number; wall_pixels:number;
  changed_pixels:number|null; png_blake3:string; preview?:string;
}
export interface GuestTest {
  arch:string; memory_mib:number; disk_mib:number; boot_millis:[number,number]; elapsed_millis:number;
}
export type ComputeRequest = {project:string; minutes:number; cores:number; review:boolean};
export interface ComputePreview {
  request:ComputeRequest; spec:string; snapshot:string; epoch:number; approval:string;
  bytes:number; inputs:MapOf<string[]>; checks:string[]; reviewers:MapOf<string>; model_mib:number;
  guest:GuestLimits; cache_mib:number; sync_mib:number; idle_seconds:number; utc_hours:number[]; expires:number;
}
export interface OfferStatus {
  active:boolean; scope?:ComputePreview; blocked?:string|null;
  summary:{project:string; started:number; until:number; ended:number|null; reason:string|null;
    checks:number; reviews:number; interrupted:number; worker_seconds:number; transfer_bytes:number;
    last_candidate:string|null}|null;
}

export interface ReleaseCheck {
  installed:string;latest:string|null;state:'available'|'current'|'ahead'|'unpublished';page:string
}
type Intent = 'maintenance_status' | 'renewal_window' | 'stop_renewals' | 'model_trials' | 'set_model_trials' | 'retest_local' | 'trial_terms' | 'inspect_intake' | 'enable_intake' | 'check_intake' | 'disable_intake' | 'intake_status' | 'dismiss_intake' | 'doctor' | 'check_release' | 'relocate' | 'check_guest' | 'check_graphics' | 'local_template' | 'preview_checkouts' | 'connect_checkouts' | 'game_template' | 'kithrail_template' | 'create_example' | 'create_team_example' | 'inspect_repository' | 'inspect_revisions' | 'update_revisions' | 'preview_repository' | 'import_repository' | 'status' | 'portrait' | 'create' | 'update_project' | 'objective' | 'steer' | 'plan' | 'audience' | 'announce' | 'message' | 'mention' | 'respond'
  | 'note' | 'answer' | 'reopen' | 'cancel' | 'permit' | 'pause' | 'stop_local' | 'contribute' | 'account' | 'billing_history' | 'withdraw' | 'thread' | 'decisions' | 'decision' | 'search'
  | 'preview_compute' | 'offer_compute' | 'end_offer' | 'verify_holdings' | 'review_groups' | 'retry_review'
  | 'outcome' | 'challenge_finding' | 'resolve_finding' | 'change_trial' | 'rewards' | 'confirm_machine' | 'track_volume' | 'agent'
  | 'physical_limits' | 'farm' | 'recap' | 'network_activity'
  | 'withdraw_publisher' | 'symbols' | 'evidence' | 'visual_assessment' | 'patch' | 'invite' | 'join' | 'revoke' | 'ticket' | 'pair' | 'profile' | 'refresh' | 'setup_environment' | 'setup_local' | 'setup_team' | 'project_focus' | 'set_project_focus' | 'model_licenses' | 'set_model_licenses' | 'inspect_ollama' | 'ollama_terms' | 'import_ollama' | 'test_ollama' | 'inspect_cargo' | 'prepare_cargo' | 'remove_cargo' | 'cancel_install' | 'detach' | 'baseline' | 'benchmark_model' | 'benchmark_edits' | 'adoption' | 'preview_share' | 'share' | 'provider_models' | 'codex_login' | 'codex_logout' | 'cancel_login' | 'setup_provider';

export function request<T = unknown>(op:Intent, args:Record<string,unknown> = {}):Promise<T> {
  return invoke<T>('control', {request:{...args,op}});
}
export type Exposure={micros:number;units:number};
export type MeteredBatch={completed:number;limit:{calls:number;ceiling_micros:number}};
export function addProviderKey(service:'claude'|'cursor',account:string) {
  return invoke<boolean>('add_provider_key',{service,account});
}
export type ClaudeCodeStatus =
  | {state:'connected';plan:'pro'|'max'|'ultra'|'team'|'enterprise';expires_at:number|null}
  | {state:'signed_out'|'missing'|'expired'|'unverified'|'storage_warning'};
export type ClaudeCodeAction = 'status'|'login'|'logout';
export function claudeCodeAuth(action:ClaudeCodeAction) {
  return invoke<ClaudeCodeStatus>('claude_code_auth',{action});
}
export function cancelClaudeCodeLogin() {
  return invoke<void>('cancel_claude_code_login');
}
export function ready(version:number){return invoke('dashboard_ready',{version});}
export function connect() { return invoke('connect_node'); }
export function restartPausedNode(device:string,expected:string,online:boolean) {
  return invoke<void>('restart_paused_node',{device,expected,online});
}
export function subscribe(cb:()=>void) { return listen('organization-changed',cb); }
export const short = (s?:string|null) => s ? s.slice(0,8) : '—';
type ReviewVerdict = 'approve' | 'reject' | 'incomplete' | 'invalid';
export interface BenchmarkConditions {
  model:string; weights_sha256:string; license:string; license_sha256:string[];
  formatter:string|null; suite:string; system:string; architecture:string;
  gpu:boolean; threads:number; max_tokens:number;
}
export interface EditBenchmark {
  at:number; generated:number; millis:number; peak_mib:number;
  conditions:BenchmarkConditions;
  observations:{case:string;correction:boolean;verdict:'exact'|'unchanged'|'different'|'invalid'}[];
}
export interface ReviewBenchmark {
  conditions?:BenchmarkConditions;
  at:number; correct:number; false_approvals:number; unsafe_cases:number;
  generated:number; millis:number; output_limit:number;
  observations:{case:string;edit:string;expected:ReviewVerdict;actual:ReviewVerdict;explanation:string}[];
}
export const label = (s:string) => s.replace(/_/g,' ').replace(/^./, c => c.toUpperCase());
export const ratio = (v:number,max:number) => max > 0 ? Math.min(100,Math.round(v*100/max)) : 0;
export const rate = (v:number,max:number) => max > 0 ? ratio(v,max)+'%' : '—';
export const number = (v:number) => Intl.NumberFormat().format(v);
// Stored as thousandths. Rounding to hundredths can hide a deciding vote.
export const reviewWeight = (points:number) => (points/1000).toFixed(3);
export function size(bytes:number) {
  if (bytes < 1024) return bytes+' B';
  const n=Math.min(4,Math.floor(Math.log(bytes)/Math.log(1024)));
  return (bytes/(1024**n)).toFixed(n===1?0:1)+' '+['B','KiB','MiB','GiB','TiB'][n];
}
export function phaseDetails(p:NonNullable<Snapshot['jobs'][number]['progress']>) {
  const labels=[p.phase??''];
  if(p.cpu_threads!=null)labels.push(p.cpu_threads+' CPU thread'+(p.cpu_threads===1?'':'s'));
  if(p.first_text_ms!=null)labels.push('First text in '+(p.first_text_ms<1000?p.first_text_ms+' ms':(p.first_text_ms/1000).toFixed(1)+' s'));
  if(p.response_bytes)labels.push(size(p.response_bytes));
  return labels.join(' · ');
}
export function idleDuration(seconds:number) {
  const mins=Math.floor(seconds/60), secs=seconds%60;
  if(!mins)return secs===1?'1 second':secs+' seconds';
  if(!secs)return mins===1?'1 minute':mins+' minutes';
  return mins+'m '+secs+'s';
}
export function elapsed(at:number, now:number) {
  const seconds=Math.max(0,now-at);
  if (at===0) return 'Never synced';
  if (seconds<10) return 'Just now';
  if (seconds<60) return seconds+'s ago';
  if (seconds<3600) return Math.floor(seconds/60)+'m ago';
  if (seconds<86400) return Math.floor(seconds/3600)+'h ago';
  return new Date(at*1000).toLocaleDateString(undefined,{month:'short',day:'numeric'});
}
export const catalog = {
  face:['Soft','Round','Angular'], hair:['Sweep','Buns','Bob','Layered','Ponytail','Braids'],
  eyes:['Wide','Focused','Bright','Relaxed'],expression:['Smile','Determined','Delighted','Quiet'],
  outfit:['Jacket','Sailor','Hoodie','Uniform'],accessory:['None','Headset','Glasses','Star','Pins','Earrings'],
  skin:['Ivory','Peach','Honey','Tan','Chestnut','Ebony'],
  hair_color:['Midnight','Silver','Auburn','Blue','Lilac','Rose','Honey','Teal','Umber','Jade'],
  eye_color:['Cyan','Violet','Amber','Pink','Teal','Blue','Red','Lime'],
  accent:['Cyan','Violet','Amber','Pink','Teal','Blue','Red','Lime']
};
export const samples:Avatar[] = [
  {version:1,face:2,hair:3,eyes:1,expression:1,outfit:2,accessory:2,skin:3,hair_color:0,eye_color:4,accent:4},
  {version:1,face:0,hair:4,eyes:2,expression:0,outfit:0,accessory:1,skin:1,hair_color:1,eye_color:1,accent:1},
  {version:1,face:1,hair:1,eyes:0,expression:2,outfit:1,accessory:3,skin:2,hair_color:5,eye_color:2,accent:2}
];
export const clone = <T>(x:T):T => JSON.parse(JSON.stringify(x));

export type NativeExport =
  | {kind:'pair_challenge';chain_id:number;address:string}
  | {kind:'agent_registration';project:string;agent:string}
  | {kind:'work_handoff';project:string;agent:string;candidate:string;role:string;contribution:string;acknowledge_private:true}
  | {kind:'patch';project:string;candidate:string;repo:string}
  | {kind:'artifact';project:string;object:string}
  | {kind:'document'|'example';project:string;candidate:string}
  | {kind:'backup'|'recovery'|'linux_worker'};
export const saveRecord = (record:NativeExport) =>
  invoke<{name:string;bytes?:number}|null>('save_record',{record});
export const chooseOllama = () => invoke<string|null>('choose_ollama_directory');
export const chooseRepository = () => invoke<string|null>('choose_repository');

export interface BackupCheck { device:string;name:string;projects:number;bytes:number }
export const verifyBackup=()=>invoke<BackupCheck|null>('verify_backup');
export const contractChallenge=(expected:string)=>invoke<boolean>('contract_challenge',{expected});
export const pairWallet=()=>invoke<boolean>('pair_wallet');
export const importStatement=(source:string|null)=>invoke<boolean>('import_statement',{source});
export const importPoolStatement=()=>invoke<boolean>('import_pool_statement');
