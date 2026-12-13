//! Side-by-side layout for events that overlap inside one day column, and lane packing
//! for bars that span whole days. A port of the design's `layout.js`.

/// One timed item in a day column, in minutes from the day's start (`e > s`).
#[derive(Clone, Copy, Debug)]
pub struct Span {
    pub s: f32,
    pub e: f32,
}

/// Where an item sits across its column, as fractions of the column width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub left: f32,
    pub width: f32,
}

/// Lay out the items of one day column. `min_len` is the shortest span an item is
/// treated as occupying, so that very short events still get room for a line of text.
/// The result is indexed like `items`.
///
/// 1. Sort by start, longer first.
/// 2. Sweep into clusters of transitively overlapping items.
/// 3. Inside a cluster, put each item in the first column whose last item has ended.
/// 4. Let each item widen to the right across columns free for its whole span.
pub fn layout_column(items: &[Span], min_len: f32) -> Vec<Place> {
    let mut order: Vec<usize> = (0..items.len()).collect();
    let span = |i: usize| Span {
        s: items[i].s,
        e: items[i].e.max(items[i].s + min_len),
    };
    order.sort_by(|&a, &b| {
        let (a, b) = (span(a), span(b));
        a.s.total_cmp(&b.s).then(b.e.total_cmp(&a.e))
    });

    let mut out = vec![
        Place {
            left: 0.0,
            width: 1.0
        };
        items.len()
    ];
    let mut cluster: Vec<usize> = Vec::new();
    let mut cluster_end = f32::NEG_INFINITY;

    let mut flush = |cluster: &mut Vec<usize>| {
        if cluster.is_empty() {
            return;
        }
        let mut cols: Vec<Vec<usize>> = Vec::new();
        let mut col_of = vec![0usize; cluster.len()];
        for (k, &it) in cluster.iter().enumerate() {
            let c = cols
                .iter()
                .position(|col| span(*col.last().unwrap()).e <= span(it).s)
                .unwrap_or_else(|| {
                    cols.push(Vec::new());
                    cols.len() - 1
                });
            cols[c].push(it);
            col_of[k] = c;
        }
        let n = cols.len() as f32;
        for (k, &it) in cluster.iter().enumerate() {
            let me = span(it);
            let mut width = 1;
            for col in cols.iter().skip(col_of[k] + 1) {
                if col.iter().any(|&o| {
                    let o = span(o);
                    o.s < me.e && o.e > me.s
                }) {
                    break;
                }
                width += 1;
            }
            out[it] = Place {
                left: col_of[k] as f32 / n,
                width: width as f32 / n,
            };
        }
        cluster.clear();
    };

    for &it in &order {
        let sp = span(it);
        if !cluster.is_empty() && sp.s >= cluster_end {
            flush(&mut cluster);
            cluster_end = f32::NEG_INFINITY;
        }
        cluster.push(it);
        cluster_end = cluster_end.max(sp.e);
    }
    flush(&mut cluster);
    out
}

/// Pack bars with inclusive column ranges `(c0, c1)` into lanes, in the order given:
/// each takes the lowest lane free across all its columns. Returns each bar's lane and
/// the number of lanes used.
pub fn pack_lanes(items: &[(usize, usize)]) -> (Vec<usize>, usize) {
    let mut lanes: Vec<Vec<(usize, usize)>> = Vec::new();
    let mut out = Vec::with_capacity(items.len());
    for &(c0, c1) in items {
        let lane = (0..)
            .find(|&l| {
                lanes
                    .get(l)
                    .is_none_or(|row: &Vec<(usize, usize)>| !row.iter().any(|&(a, b)| a <= c1 && b >= c0))
            })
            .unwrap();
        if lane == lanes.len() {
            lanes.push(Vec::new());
        }
        lanes[lane].push((c0, c1));
        out.push(lane);
    }
    (out, lanes.len())
}
