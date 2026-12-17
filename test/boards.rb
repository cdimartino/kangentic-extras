# frozen_string_literal: true

require_relative '../lib/extras'

module SyntheticBoards
  def build_boards(home)
    @home = home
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
        ('hidden','Ghost',NULL,1,1,NULL,1,0,3),
        ('last','Done','done',0,0,NULL,0,0,4);
      SQL
    end
  end

  def sql(file, query)
    _, err, status = Open3.capture3('sqlite3', File.join(@data, file), query)
    raise err unless status.success?
  end
end
