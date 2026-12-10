interface FamilyMember {
	id: string;
	sessionId?: string | null;
	tuicSession?: string | null;
	parentSession?: string | null;
}

/** Resolve live backend identities once; views decide which relationships to display. */
export function buildTerminalFamily(members: FamilyMember[]) {
	const owner = new Map<string, string>();
	for (const { id, sessionId, tuicSession } of members) {
		for (const identity of [sessionId, tuicSession]) {
			if (identity && !owner.has(identity)) owner.set(identity, id);
		}
	}
	const parents = new Map<string, string>();
	for (const { id, parentSession } of members) {
		const parent = parentSession ? owner.get(parentSession) : undefined;
		if (parent && parent !== id) parents.set(id, parent);
	}

	// Remove only edges within cycles. A worker outside a cycle can still be
	// displayed beneath its parent, which is now reachable as a root.
	const visited = new Set<string>();
	for (const id of parents.keys()) {
		const chain = new Set<string>();
		let cur: string | undefined = id;
		while (cur !== undefined && !visited.has(cur) && !chain.has(cur)) {
			chain.add(cur);
			cur = parents.get(cur);
		}
		while (cur !== undefined && chain.has(cur) && parents.has(cur)) {
			const next = parents.get(cur);
			parents.delete(cur);
			cur = next;
		}
		for (const member of chain) visited.add(member);
	}

	const children = new Map<string, string[]>();
	for (const [id, parent] of parents) {
		const siblings = children.get(parent);
		if (siblings) siblings.push(id);
		else children.set(parent, [id]);
	}
	return {
		parentOf: (id: string) => parents.get(id),
		childrenOf: (id: string): readonly string[] => children.get(id) ?? [],
	};
}
