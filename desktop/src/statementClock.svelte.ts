import type {Snapshot} from './client';

// Only two observations are retained, both in memory. Re-rendering a tab
// or receiving the same status again must not restart a preview timer.
class Observation {
  private key = '';
  private until = 0;
  expired = $state(true);

  sample(scope:string, reading:{block:string;observed_at:number;stale:boolean},
         end:number, wall:number, elapsed:number) {
    const start=reading.observed_at;
    const key=JSON.stringify([scope,reading.block,start,end]);
    const invalid=reading.stale||!Number.isSafeInteger(start)||!Number.isSafeInteger(end)
      ||end<=start||wall<start*1000||wall>=end*1000;
    if(this.key!==key){
      this.key=key;
      this.until=elapsed+(end*1000-wall);
      this.expired=invalid;
    }else if(invalid||elapsed>=this.until){
      this.expired=true;
    }
  }

  clear(){
    this.key='';
    this.expired=true;
  }
}

export class StatementClock {
  readonly account = new Observation();
  readonly pool = new Observation();

  sample(snapshot:Snapshot|undefined, wall=Date.now(), elapsed=performance.now()){
    const rewards=snapshot?.rewards;
    if(!rewards||rewards.state==='unavailable')return;
    const account=rewards.statement;
    if(rewards.state!=='paired'||!account){
      this.account.clear();
      this.pool.clear();
      return;
    }
    const scope=JSON.stringify([snapshot?.device.id,rewards.chain_id,rewards.address,
      rewards.since,account.network,account.source]);
    // Core accepts an account observation through its 600th whole second.
    // The signed pool deadline is exclusive.
    this.account.sample(scope,account,account.observed_at+601,wall,elapsed);
    const pool=rewards.pool_statement;
    if(pool)this.pool.sample(scope,pool,pool.expires_at,wall,elapsed);
    else this.pool.clear();
  }
}
