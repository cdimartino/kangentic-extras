# frozen_string_literal: true

require 'minitest/autorun'
require_relative '../lib/extras'

class ExtrasTest < Minitest::Test
  def setup
    @home = Dir.mktmpdir
    @data = File.join(@home, 'data')
    FileUtils.mkdir_p(File.join(@data, 'projects'))
    @a = File.join(@home, 'Sample API')
    @b = File.join(@home, 'Sample Web')
    sql('index.db', 'CREATE TABLE projects(id, name, path)')
    [@a, @b].each_with_index do |dir, i|
      Dir.mkdir(dir)
      sql('index.db', "INSERT INTO projects VALUES ('p#{i}', '#{File.basename(dir)}', '#{dir.gsub("'", "''")}')")
      sql("projects/p#{i}.db", <<~SQL)
        CREATE TABLE swimlanes(id, name, role, auto_spawn, handoff_context, max_agents, is_ghost, is_archived, position);
        INSERT INTO swimlanes VALUES
        ('first','Queue','todo',0,0,NULL,0,0,0),
        ('work#{i}','Review',NULL,#{i},#{i},#{i + 1},0,0,1),
        ('other#{i}','#{i.zero? ? 'Executing' : 'In progress'}',NULL,1,1,NULL,0,0,2),
        ('old','Review',NULL,1,1,NULL,0,1,3),
        ('last','Done','done',0,0,NULL,0,0,4);
      SQL
    end
  end

  def teardown
    FileUtils.remove_entry_secure(@home)
  end

  def sql(file, query)
    _, err, status = Open3.capture3('sqlite3', File.join(@data, file), query)
    raise err unless status.success?
  end

  def run_tool(*args, input: '', success: true)
    out, err, status = Open3.capture3({ 'HOME' => @home, 'KANGENTIC_DATA' => @data },
                                     File.join(Extras::ROOT, 'bin/kextra'), *args, stdin_data: input)
    assert_equal success, status.success?, out + err
    out + err
  end

  def local(dir)
    File.join(dir, Extras::LOCAL)
  end

  def test_preview_apply_repeat_and_backup
    original = '{"prompts":[{"starter":"sample"}],"other":1}'
    File.write(local(@a), original)
    assert_includes run_tool('prompts', '--all'), 'Preview only'
    refute File.exist?(local(@b))
    assert_equal original, File.read(local(@a))
    run_tool('prompts', '--all', '--apply')
    data = JSON.parse(File.read(local(@a)))
    assert_equal 1, data['other']
    assert_equal 'sample', data['prompts'].first['starter']
    assert_equal Extras::PROMPT_ID, data['prompts'].last['id']
    assert_includes run_tool('prompts', '--all', '--apply'), 'Already up to date'
    backups = Dir.glob("#{@home}/.local/state/kangentic-extras/backups/*")
    assert_equal 1, backups.size
    assert_equal original, File.read(File.join(backups.first, '0.json'))
    assert_nil JSON.parse(File.read(File.join(backups.first, 'manifest.json'))).last['original']
  end

  def test_template_uses_destination_id_and_preserves_unrelated_fields
    File.write(local(@b), '{"columns":[{"id":"work1","color":"blue"}]}')
    run_tool('configure', input: "1\n1\nall\nAPPLY\n")
    row = JSON.parse(File.read(local(@b)))['columns'].first
    assert_equal ['work1', 'blue', false, false, 1], row.values_at('id', 'color', 'autoSpawn', 'handoffContext', 'maxAgents')
    refute File.exist?(local(@a))
  end

  def test_menu_cancel_and_confirm
    input = "2\nall\n1\n3\n4\n"
    run_tool(input: input + "\n")
    refute File.exist?(local(@a))
    run_tool(input: input + "APPLY\n")
    [@a, @b].each { |dir| assert_equal 4, JSON.parse(File.read(local(dir)))['columns'].first['maxAgents'] }
  end

  def test_private_mapping
    run_tool('set', '--map', File.join(Extras::ROOT, 'examples/board-groups.example.json'),
             '--group', 'delivery', '--set', 'autoSpawn=false', '--apply')
    assert_equal [{ 'id' => 'other1', 'autoSpawn' => false }], JSON.parse(File.read(local(@b)))['columns']
  end

  def test_no_writes_on_invalid_target
    ['Executing', 'Queue', 'Done'].each do |label|
      run_tool('set', '--all', '--column', label, '--set', 'autoSpawn=false', '--apply', success: false)
    end
    sql('projects/p1.db', "INSERT INTO swimlanes VALUES ('extra','Review',NULL,1,1,NULL,0,0,5)")
    run_tool('set', '--all', '--column', 'Review', '--set', 'maxAgents=8', '--apply', success: false)
    refute File.exist?(local(@a))
  end

  def test_invalid_json_duplicate_keys_and_symlinks_block_entire_batch
    ['{', '{"x":1,"x":2}', '{"prompts":false}'].each do |content|
      File.write(local(@b), content)
      run_tool('prompts', '--all', '--apply', success: false)
      refute File.exist?(local(@a))
    end
    File.unlink(local(@b))
    File.symlink(local(@a), local(@b))
    run_tool('prompts', '--all', '--apply', success: false)
    refute File.exist?(local(@a))
  end

  def test_legacy_prompt_migration_guard
    Dir.mkdir(File.join(@b, '.kangentic'))
    File.write(File.join(@b, '.kangentic/config.json'), '{"boardPrompts":{}}')
    run_tool('prompts', '--all', '--apply', success: false)
    refute File.exist?(local(@a))
  end

  def test_detects_external_edits
    edit = Extras::Edit.new(Extras.boards(@data).first)
    edit.prompt
    File.write(local(@a), '{"new":1}')
    assert_raises(RuntimeError) { edit.write }
    assert_equal '{"new":1}', File.read(local(@a))
  end
end
