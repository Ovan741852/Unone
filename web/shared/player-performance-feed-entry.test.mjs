// Exercise the real player's small consumer boundary (web/player/performance.mjs), without its VM,
// scheduler or renderer. Diagnostic-only failures must not escape that boundary.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createPlayerCompletionMetrics} from './player-completion.mjs';
import {createPlayerPerformance} from '../player/performance.mjs';

/** The player's performance report with the feed asked for, over `dataset` as the page's own. */
function consumer(dataset,completion=createPlayerCompletionMetrics({now:()=>10})){
 for(const [key,value] of Object.entries({window:{},location:{search:'?unone_performance_feed=1'},document:{body:{dataset}}}))Object.defineProperty(globalThis,key,{value,configurable:true,writable:true});
 return createPlayerPerformance({completion,run:()=>({droppedSteps:null,paused:false,backend:'main'}),parts:()=>({}),owners:()=>({})});
}
test('a failed publication and failed diagnostic error sink cannot escape into RAF handling',()=>{
 let reads=0,reports=0;
 const dataset={};Object.defineProperty(dataset,'playerCompletionFeedError',{set(){reports++;throw Error('DOM sink failed');}});
 const c=consumer(dataset,{snapshot(){reads++;throw Error('snapshot failed');}});
 assert.doesNotThrow(()=>c.publish());assert.equal(reads,1);assert.equal(reports,1);
 assert.doesNotThrow(()=>c.publish());assert.doesNotThrow(()=>c.dispose());assert.equal(reads,1,'a feed that failed once is over');
});
test('teardown releases the feed before deletion errors and leaves other cleanup runnable',()=>{
 let deletions=0,remainingCleanup=false;
 const dataset=new Proxy({},{deleteProperty(){deletions++;throw Error('cannot delete report');}}),c=consumer(dataset);
 c.publish();assert(dataset.playerCompletion,'the feed is on the page');
 assert.doesNotThrow(()=>{c.stopFeed();remainingCleanup=true;});
 assert.equal(remainingCleanup,true);assert.equal(deletions,1);
 assert.equal(dataset.playerCompletionFeedError,'cannot delete report');c.stopFeed();assert.equal(deletions,1);
});
