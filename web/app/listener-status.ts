// Listener check-ins do not announce a change to open pages, so a snapshot is
// fetched again at this age even when nothing else has changed.
const SNAPSHOT_MAX_AGE=30000;
export function snapshotExpiry(taken:number,others:number[]):number{
 return Math.min(taken+SNAPSHOT_MAX_AGE,...others);
}
// A listener checks in while its seat is being listened for. Three minutes without
// a check mean nothing is listening, whatever mode it last reported. Both times are
// the server's: the check's, and the snapshot's. The browser's clock plays no part.
export function listenerStatus(at:number,mode:string,snapshot:number):string{
 if(!at)return "No listener check recorded";
 return snapshot-at>180000?"Offline":mode;
}
