// A listener checks in every minute while its seat is being listened for. Three
// missed checks mean nothing is listening, whatever mode it last reported.
export function listenerStatus(at:number,mode:string,now:number):string{
 if(!at)return "No listener check recorded";
 return now-at>180000?"Offline":mode;
}
