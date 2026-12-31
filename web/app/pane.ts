type Pane = {box:string; sent:boolean};

// null/false is an answered request without Sent access. undefined is pending.
export function sentContext(
  hints:string[], previous:Pane|undefined, known:Set<string>,
  sentMailbox:string|null|undefined, threadBox?:string, sentVisible?:boolean, confirmedSibling?:string,
):Pane|undefined {
  const hint = hints.length ? (hints.length === 1 ? hints[0] : "") :
    previous?.sent ? previous.box : undefined;
  if (hint === undefined) return previous && known.has(previous.box) ? previous : undefined;
  if (threadBox !== undefined) {
    if (hint !== threadBox || sentVisible === false) return undefined;
    if (sentVisible) return {box:threadBox,sent:true};
  } else if (sentMailbox !== undefined) {
    // The desk resolves archived senders and historical aliases. A forged
    // hint cannot substitute a different mailbox for the authenticated result.
    return sentMailbox ? {box:sentMailbox,sent:true} : undefined;
  }
  return previous?.sent && previous.box === hint && (known.has(hint) || confirmedSibling === hint) ? previous : undefined;
}

export function currentAddress(name:string, agents?:[string,number,string][]) {
  return agents?.find(([, ,original])=>original===name)?.[0] ?? name;
}
