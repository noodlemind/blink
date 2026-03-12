import Database from 'better-sqlite3';
import * as sqliteVec from 'sqlite-vec';

describe('sqlite-vec spike', () => {
  it('loads sqlite-vec extension and performs vector search', () => {
    const db = new Database(':memory:');
    sqliteVec.load(db);

    // Verify extension loaded
    const version = db.prepare("SELECT vec_version()").pluck().get();
    expect(version).toBeDefined();

    // Create vector table (vec0 uses rowid as primary key)
    db.exec(`
      CREATE VIRTUAL TABLE test_vec USING vec0(
        embedding float[4] distance_metric=cosine
      )
    `);

    // Insert vectors — better-sqlite3 requires Buffer, not ArrayBuffer
    // vec0 needs BigInt for explicit rowid assignment
    const toBuffer = (arr: number[]) => Buffer.from(new Float32Array(arr).buffer);
    const insert = db.prepare('INSERT INTO test_vec(rowid, embedding) VALUES (?, ?)');
    insert.run(BigInt(1), toBuffer([1, 0, 0, 0]));
    insert.run(BigInt(2), toBuffer([0, 1, 0, 0]));
    insert.run(BigInt(3), toBuffer([0.9, 0.1, 0, 0]));

    // Search for similar vectors (closest to [1, 0, 0, 0])
    const query = toBuffer([1, 0, 0, 0]);
    const results = db.prepare(`
      SELECT rowid, distance
      FROM test_vec
      WHERE embedding MATCH ?
      ORDER BY distance
      LIMIT 3
    `).all(query) as Array<{ rowid: number; distance: number }>;

    expect(results).toHaveLength(3);
    expect(results[0].rowid).toBe(1); // exact match
    expect(results[0].distance).toBeCloseTo(0, 5);
    expect(results[1].rowid).toBe(3); // second closest

    db.close();
  });
});
