import {inFocus, type Project, type ProjectMode, type TeamCoverage, type WorkerRoles} from './client';

// Rust calculates authority and independence. The dashboard only describes
// gaps, so it never infers a remote worker's availability or payment limits.
export function roleSummary(r:WorkerRoles) {
  const needs=[];
  if(!r.planners)needs.push('a planner');
  if(!r.authors)needs.push('an author');
  if(r.independent<2)needs.push(r.independent===0?'two independent reviewers':'one more independent reviewer');
  if(!needs.length)return 'Routine work covered';
  return 'Needs '+new Intl.ListFormat('en',{type:'conjunction'}).format(needs);
}

export function roleNotes(c:TeamCoverage) {
  const reserved=c.directed.agents-c.general.agents;
  return [
    c.pending&&c.pending+' awaiting registration',
    c.restricted&&c.restricted+' outside provider or license rules',
    c.delayed&&c.delayed+' waiting to retry',
    c.unfunded&&c.unfunded+' without available allowance',
    c.provider_paused&&c.provider_paused+' paused by provider limits',
    reserved>0&&reserved+(reserved===1?' agent needs':' agents need')+' the reserved allowance'
  ].filter(Boolean).join(' · ');
}

export function operatorSummary(c:TeamCoverage) {
  if(c.operator_missing)return 'Ask the owner to assign this device to an operator before contributing changes or reviews.';
  if(c.directed.authors)return 'Work written here needs a validator and two reviewers from three other operators.';
  if(c.directed.reviewers || c.validation)return 'This device can fill one independent seat on work by another operator.';
  return 'Routine changes need four operators across authorship, validation and review.';
}

export function teamSummary(c:TeamCoverage) {
  if(c.operator_reviews)return operatorSummary(c);
  if(!c.directed.covered)return roleSummary(c.directed);
  // The reserve covers model calls. Candidate checks need a separate grant.
  if(!c.validation)return 'Candidate checks need a trusted validator';
  if(!c.general.covered)return 'Enough models for human requests and critical work only';
  return roleSummary(c.general);
}

export function coverageSummary(p:Project,focus?:ProjectMode) {
  if(p.role==='contributor')return 'Contributor access';
  if(p.paused)return 'Project paused';
  if(p.pending)return 'Waiting for sync';
  if(focus&&!inFocus(focus,p.id))return 'Outside project focus';
  const c=p.coverage;
  if(!c?.enrolled)return 'Review project access';
  if(c.provider_paused&&!c.directed.agents)return 'Check provider limits';
  if(c.pending&&!c.directed.agents)return 'Awaiting registration';
  if(c.unfunded&&!c.directed.agents)return 'Check the allowance';
  return teamSummary(c);
}
