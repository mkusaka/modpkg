// RFC 1951 canonical codes. Equal weights follow zlib's depth ordering,
// including its right-child tie break, so the emitted trees are reproducible.
#[derive(Clone, Copy, Default)]
struct Node {
    weight: (usize, usize),
    parent: usize,
}
fn sift(nodes: &[Node], heap: &mut [usize], mut i: usize) {
    loop {
        let mut child = 2 * i + 1;
        if child >= heap.len() {
            break;
        }
        if child + 1 < heap.len() && nodes[heap[child + 1]].weight <= nodes[heap[child]].weight {
            child += 1
        }
        if nodes[heap[i]].weight <= nodes[heap[child]].weight {
            break;
        }
        heap.swap(i, child);
        i = child;
    }
}

pub(super) fn lengths(freq: &[usize], limit: usize) -> Vec<u8> {
    let n = freq.len();
    let mut nodes = Vec::with_capacity(2 * n);
    let mut heap = Vec::new();
    for (i, &f) in freq.iter().enumerate() {
        nodes.push(Node {
            weight: (f, 0),
            parent: 0,
        });
        if f > 0 {
            heap.push(i);
        }
    }
    while heap.len() < 2 {
        let symbol = match heap.last() {
            None => 0,
            Some(0) => 1,
            Some(1) => 2,
            _ => 0,
        };
        nodes[symbol].weight = (1, 0);
        heap.push(symbol);
    }
    let size = heap.iter().max().unwrap() + 1;
    for i in (0..heap.len() / 2).rev() {
        sift(&nodes, &mut heap, i)
    }
    let mut order = Vec::with_capacity(2 * heap.len());
    while heap.len() > 1 {
        let a = heap.swap_remove(0);
        sift(&nodes, &mut heap, 0);
        let b = heap[0];
        order.extend([a, b]);
        let (af, ad) = nodes[a].weight;
        let (bf, bd) = nodes[b].weight;
        nodes[a].parent = nodes.len();
        nodes[b].parent = nodes.len();
        heap[0] = nodes.len();
        nodes.push(Node {
            weight: (af + bf, ad.max(bd) + 1),
            parent: 0,
        });
        sift(&nodes, &mut heap, 0);
    }
    let mut lengths = vec![0u8; nodes.len()];
    let mut excess = 0;
    let mut counts = [0usize; 16];
    for &i in order.iter().rev() {
        let width = 1 + usize::from(lengths[nodes[i].parent]);
        excess += usize::from(width > limit);
        let len = width.min(limit);
        lengths[i] = len as u8;
        if i < n {
            counts[len] += 1;
        }
    }
    // Split shorter leaves to free space for overlong codes at the limit.
    if excess > 0 {
        while excess > 0 {
            let mut k = limit - 1;
            while counts[k] == 0 {
                k -= 1;
            }
            counts[k] -= 1;
            counts[k + 1] += 2;
            counts[limit] -= 1;
            excess = excess.saturating_sub(2);
        }
        let mut symbols = order.into_iter().filter(|&i| i < n);
        for k in (1..=limit).rev() {
            for _ in 0..counts[k] {
                lengths[symbols.next().unwrap()] = k as u8;
            }
        }
    }
    lengths.truncate(size);
    lengths
}

pub(super) fn codes(widths: &[u8]) -> Vec<(u16, u8)> {
    let mut next = [0u16; 16];
    for &w in widths {
        if w != 0 {
            next[w as usize] += 1;
        }
    }
    let mut base = 0;
    for slot in next.iter_mut().skip(1) {
        let start = base;
        base = (start + *slot) << 1;
        *slot = start;
    }
    widths
        .iter()
        .map(|&w| {
            if w == 0 {
                return (0, 0);
            }
            let code = &mut next[w as usize];
            let bits = code.reverse_bits() >> (16 - w);
            *code += 1;
            (bits, w)
        })
        .collect()
}
