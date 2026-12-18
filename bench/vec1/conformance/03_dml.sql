-- INSERT, UPDATE and DELETE: rowids, the checks on the vector, the metadata columns.
CREATE VIRTUAL TABLE t USING vec1(vector, color, size);
INSERT INTO t(vector, color, size) VALUES (vec1_from_json('[1,2,3,4]'), 'red', 10);
INSERT INTO t(vector, color, size) VALUES (vec1_from_json('[2,3,4,5]'), 'blue', 20);
INSERT INTO t(rowid, vector, color, size) VALUES (10, vec1_from_json('[3,4,5,6]'), 'green', 30);
INSERT INTO t(vector, color, size) VALUES (vec1_from_json('[4,5,6,7]'), NULL, NULL);
INSERT INTO t(vector) VALUES (vec1_from_json('[9,9,9,9]'));
SELECT rowid, vec1_to_json(vector), color, size FROM t ORDER BY rowid;
SELECT count(*) FROM t;
SELECT rowid, color FROM t WHERE rowid = 10;
SELECT rowid, color FROM t WHERE rowid = 11;
SELECT rowid, color FROM t WHERE rowid = 'x';
SELECT rowid FROM t WHERE rowid > 2 ORDER BY rowid;
SELECT t.rowid, vec1_to_json(t.vector) FROM t WHERE rowid IN (1, 10) ORDER BY rowid;
-- a taken rowid
INSERT INTO t(rowid, vector) VALUES (1, vec1_from_json('[0,0,0,0]'));
INSERT INTO t(rowid, vector) VALUES (1, vec1_from_json('[0,0,0,0]')) ON CONFLICT DO NOTHING;
INSERT OR REPLACE INTO t(rowid, vector, color) VALUES (2, vec1_from_json('[0,0,0,1]'), 'replaced');
SELECT rowid, vec1_to_json(vector), color FROM t WHERE rowid = 2;
INSERT OR IGNORE INTO t(rowid, vector) VALUES (2, vec1_from_json('[7,7,7,7]'));
SELECT rowid, vec1_to_json(vector), color FROM t WHERE rowid = 2;
-- the vector that is refused
INSERT INTO t(vector) VALUES (vec1_from_json('[1,2,3]'));
INSERT INTO t(vector) VALUES (vec1_from_json('[1,2,3,4,5]'));
INSERT INTO t(vector) VALUES (NULL);
INSERT INTO t(vector) VALUES (42);
INSERT INTO t(vector) VALUES (1.5);
INSERT INTO t(vector) VALUES ('1,2,3,4');
INSERT INTO t(vector) VALUES (x'0000');
INSERT INTO t(vector) VALUES (vec1_from_json('[1,2,3,inf]'));
INSERT INTO t(vector) VALUES (vec1_from_json('[1,2,nan,4]'));
INSERT INTO t(vector) VALUES (vec1_from_json('[-inf,2,3,4]'));
INSERT INTO t(color) VALUES ('no vector');
SELECT count(*) FROM t;
-- UPDATE: the vector, a metadata column, the rowid
UPDATE t SET color = 'purple' WHERE rowid = 1;
SELECT rowid, vec1_to_json(vector), color, size FROM t WHERE rowid = 1;
UPDATE t SET vector = vec1_from_json('[5,5,5,5]') WHERE rowid = 1;
SELECT rowid, vec1_to_json(vector), color, size FROM t WHERE rowid = 1;
UPDATE t SET size = size + 1 WHERE size IS NOT NULL;
SELECT rowid, size FROM t ORDER BY rowid;
UPDATE t SET rowid = 20 WHERE rowid = 1;
SELECT rowid, vec1_to_json(vector), color FROM t ORDER BY rowid;
UPDATE t SET rowid = 10 WHERE rowid = 20;
UPDATE t SET vector = vec1_from_json('[1,2]') WHERE rowid = 20;
UPDATE t SET vector = NULL WHERE rowid = 20;
UPDATE t SET vector = 'abcd' WHERE rowid = 20;
UPDATE t SET vector = vec1_from_json('[1,nan,3,4]') WHERE rowid = 20;
SELECT rowid, vec1_to_json(vector) FROM t WHERE rowid = 20;
-- DELETE
DELETE FROM t WHERE rowid = 20;
DELETE FROM t WHERE rowid = 20;
SELECT rowid FROM t ORDER BY rowid;
-- a new row takes the largest rowid + 1, as in an ordinary table
INSERT INTO t(vector) VALUES (vec1_from_json('[1,1,1,1]'));
SELECT max(rowid) FROM t;
DELETE FROM t WHERE rowid = (SELECT max(rowid) FROM t);
INSERT INTO t(vector) VALUES (vec1_from_json('[2,2,2,2]'));
SELECT max(rowid) FROM t;
DELETE FROM t;
SELECT count(*) FROM t;
-- last_insert_rowid
INSERT INTO t(rowid, vector) VALUES (500, vec1_from_json('[1,1,1,1]'));
SELECT last_insert_rowid();
INSERT INTO t(vector) VALUES (vec1_from_json('[1,1,1,2]'));
SELECT last_insert_rowid();
-- INSERT ... SELECT
WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 5)
INSERT INTO t(vector, color) SELECT vec1_from_json('[' || i || ',0,0,0]'), 'gen' FROM n;
SELECT count(*), min(color), max(color) FROM t;
-- a table with the vector column named by the user
CREATE VIRTUAL TABLE u USING vec1(emb, tag);
INSERT INTO u(emb, tag) VALUES (vec1_from_json('[1,0]'), 'x');
SELECT rowid, vec1_to_json(emb), tag FROM u;
SELECT vec1_to_json(vector) FROM u;
-- a vector of one element, and of more than 4096
CREATE VIRTUAL TABLE v1e USING vec1(vector);
INSERT INTO v1e(vector) VALUES (x'0000803f');
INSERT INTO v1e(vector) VALUES (x'0000803f0000803f');
SELECT count(*) FROM v1e;
CREATE VIRTUAL TABLE vbig USING vec1(vector);
INSERT INTO vbig(vector) VALUES (zeroblob(4 * 4097));
INSERT INTO vbig(vector) VALUES (zeroblob(4 * 4096));
SELECT count(*) FROM vbig;
INSERT INTO vbig(vector) VALUES (zeroblob(4 * 4096 + 1));
